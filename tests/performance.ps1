#requires -Version 7.0
# Use a --features ui-test build, not a distribution EXE. Timings include IPC and decoding.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$Pdf,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [ValidateRange(1,15)][int]$Rounds=3,
    [switch]$PageList,
    [switch]$StartupOnly,
    [ValidatePattern('^\d+x\d+$')][string]$Size='1376x888'
)
$ErrorActionPreference='Stop'
$app=(Resolve-Path -LiteralPath $Exe).Path
$source=(Resolve-Path -LiteralPath $Pdf).Path
$digest=(Get-FileHash -LiteralPath $source).Hash
$out=[IO.Path]::GetFullPath($OutputDirectory)
if(Test-Path -LiteralPath $out){throw "Select a new output directory: $out"}
$results=[Collections.Generic.List[object]]::new()
$previous=@{}
foreach($key in 'PDF_EDITOR_TEST_PROFILE','PDF_EDITOR_TEST_SIZE','PDF_EDITOR_TEST_CASE'){
    $previous[$key]=[Environment]::GetEnvironmentVariable($key,'Process')
}
try {
    $env:PDF_EDITOR_TEST_CASE=if($StartupOnly){'startup-time'}elseif($PageList){'page-list'}else{'performance'}
    $env:PDF_EDITOR_TEST_SIZE=$Size
    foreach($round in 1..$Rounds){
        $dir=[IO.Directory]::CreateDirectory("$out\run-$round").FullName
        $env:PDF_EDITOR_TEST_PROFILE=$dir
        $startedAt=[DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
        $p=Start-Process -FilePath $app -ArgumentList ('"'+$source+'"') -WindowStyle Hidden -PassThru -WorkingDirectory $dir -RedirectStandardError "$dir\stderr.txt"
        # The original full-grid implementation may take over two minutes
        # to open, navigate and search the 10,000-page test document.
        if(!$p.WaitForExit(180000)){
            if(!$p.HasExited){$p.Kill()}
            throw "Editor timed out. Check the ui-test build and $dir"
        }
        $p.WaitForExit()
        if($p.ExitCode -ne 0){
            Get-Content -LiteralPath "$dir\stderr.txt" -Tail 5
            throw "Benchmark failed ($($p.ExitCode))"
        }
        $log=Get-Content -LiteralPath "$dir\events.log" -Encoding utf8
        if(!($log -match ' ms  done$') -or ($log -match ' ms  fail:') -or !($log -match ' ms  perf ')){
            throw "Incomplete benchmark in $dir"
        }
        $calls=0
        foreach($line in $log){
            if($line -match ' ms  Request \d+ "render"$'){$calls++}
            if($line -match ' ms  perf-start$'){$calls=0}
            if($line -match ' ms  perf (\{.*\})$'){
                $row=ConvertFrom-Json -InputObject $Matches[1]
                $ms=if ($row.name -eq 'open-first') { $row.decodedAt-$startedAt } else { $row.ms }
                $results.Add([pscustomobject]@{run=$round;name=$row.name;ms=$ms;chars=$row.chars;nodes=$row.nodes;renderCalls=$calls;visible=$row.visible;firstMs=$row.firstMs;fourMs=$row.fourMs})
                $calls=0
            }
        }
        Write-Output "PASS $round"
    }
    $results | Export-Csv "$out\measurements.csv"
    $results | Group-Object name | ForEach-Object {
        $times=@($_.Group.ms | Sort-Object)
        $mid=[int][Math]::Floor($times.Count/2)
        $median=($times[$mid]+$times[$times.Count-1-$mid])/2
        $summary=[ordered]@{name=$_.Name;medianMs=$median;minMs=$times[0];maxMs=$times[-1];nodes=$_.Group[0].nodes}
        if($PageList){
            $first=@($_.Group.firstMs | Sort-Object)
            $summary.firstMs=($first[$mid]+$first[$first.Count-1-$mid])/2
            if($null -ne $_.Group[0].fourMs){
                $four=@($_.Group.fourMs | Sort-Object)
                $summary.fourMs=($four[$mid]+$four[$four.Count-1-$mid])/2
            }
            $summary.visible=$_.Group[0].visible
            $summary.calls=$_.Group[0].renderCalls
        } else {$summary.chars=$_.Group[0].chars}
        [pscustomobject]$summary
    } | Format-Table -AutoSize
} finally {
    foreach($entry in $previous.GetEnumerator()){[Environment]::SetEnvironmentVariable($entry.Key,$entry.Value,'Process')}
    if((Get-FileHash -LiteralPath $source).Hash -ne $digest){throw 'Input file changed'}
}
