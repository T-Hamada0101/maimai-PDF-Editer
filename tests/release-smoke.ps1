#requires -Version 7.0
# Only our private copy and its own PID are inspected. The profile, current directory
# and source document are independent. No test-only code is compiled into the release.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Pdf,
    [string]$SourceExe,
    [ValidateRange(1,8)][int]$Rounds=3
)
$ErrorActionPreference='Stop'
$project=Split-Path -Parent $PSScriptRoot
$work=Join-Path $project ('test-work\standalone-'+(Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
$bin=Join-Path $work 'app'
$config=Get-Content -LiteralPath "$project\brands\maimai.json" -Raw -Encoding utf8 | ConvertFrom-Json
$source=if ($SourceExe) { (Resolve-Path -LiteralPath $SourceExe).Path } else { Join-Path $project "out-maimai\$($config.executable).exe" }
$info=(Get-Item -LiteralPath $source).VersionInfo
$name=$info.OriginalFilename
$brand=@(Get-ChildItem -LiteralPath "$project\brands" -Filter '*.json' | ForEach-Object {
    Get-Content -LiteralPath $_.FullName -Raw -Encoding utf8 | ConvertFrom-Json
} | Where-Object { $_.executable+'.exe' -ceq $name -and $_.name -ceq $info.ProductName })
if ($brand.Count -ne 1) { throw 'Missing or ambiguous executable identity.' }
$brand=$brand[0]
$exe=Join-Path $bin $name
$pdfPath=(Resolve-Path -LiteralPath $Pdf).Path
$original=(Get-FileHash -LiteralPath $pdfPath).Hash
[void][IO.Directory]::CreateDirectory($bin)
Copy-Item -LiteralPath $source -Destination $exe
if ((Get-FileHash -LiteralPath $exe).Hash -ne (Get-FileHash -LiteralPath $source).Hash) { throw 'Copy mismatch' }
$expected=[IO.Path]::GetFileName($pdfPath)+'  -  '+$brand.name
$oldLocal=$env:LOCALAPPDATA
$oldCase=$env:PDF_EDITOR_TEST_CASE
if (-not ('EditorReleaseWindow' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class EditorReleaseWindow {
    [DllImport("user32.dll", CharSet=CharSet.Unicode)]
    static extern IntPtr FindWindowExW(IntPtr parent, IntPtr child, string name, string title);
    [DllImport("user32.dll")]
    static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32.dll")]
    static extern bool PostMessageW(IntPtr window, uint msg, IntPtr w, IntPtr l);
    public static string WindowClass;
    public static IntPtr ForPid(uint expected) {
        IntPtr handle = IntPtr.Zero;
        while ((handle=FindWindowExW(IntPtr.Zero,handle,WindowClass,null))!=IntPtr.Zero) {
            uint owner;
            GetWindowThreadProcessId(handle, out owner);
            if (owner==expected) return handle;
        }
        return IntPtr.Zero;
    }
    [DllImport("user32.dll", CharSet=CharSet.Unicode)]
    static extern int GetWindowTextW(IntPtr handle,System.Text.StringBuilder buf,int max);
    public static string Title(uint expected){
        var s=new System.Text.StringBuilder(520);
        var handle=ForPid(expected);
        if(handle!=IntPtr.Zero) GetWindowTextW(handle,s,s.Capacity);
        return s.ToString();
    }
    public static bool Close(uint expected) {
        var handle=ForPid(expected);
        return handle!=IntPtr.Zero && PostMessageW(handle,0x10,IntPtr.Zero,IntPtr.Zero);
    }
}
'@
}

try {
    [EditorReleaseWindow]::WindowClass=$brand.appId+'.Rust.Window'
    $env:LOCALAPPDATA=Join-Path $work 'local'
    [void][IO.Directory]::CreateDirectory($env:LOCALAPPDATA)
    $env:PDF_EDITOR_TEST_CASE='must-be-ignored-in-release'
    $denied=Start-Process -FilePath $exe -WindowStyle Hidden -WorkingDirectory $bin -PassThru -ArgumentList '--pdf-worker'
    if (!$denied.WaitForExit(8000) -or $denied.ExitCode -ne 2) { throw 'Worker ran outside AppContainer' }
    Write-Output 'PASS unsandboxed worker rejected'
    $records=@()
    for ($run=1;$run -le $Rounds;$run++) {
        $watch=[Diagnostics.Stopwatch]::StartNew()
        $p=Start-Process -FilePath $exe -WindowStyle Hidden -WorkingDirectory $bin -PassThru -ArgumentList ('"'+$pdfPath+'"')
        try {
            do {
                if ($p.HasExited) { throw "Early exit $($p.ExitCode)" }
                if ($watch.Elapsed.TotalSeconds -gt 25) { throw 'Timeout opening PDF' }
                Start-Sleep -Milliseconds 30
            } until ([EditorReleaseWindow]::Title($p.Id) -eq $expected)
            $ms=$watch.ElapsedMilliseconds
            $siblings=@(Get-Process -Name $brand.executable -ErrorAction SilentlyContinue | Where-Object { $_.Id -ne $p.Id -and $_.Path -eq $exe })
            if ($siblings.Count -ne 1) { throw "Expected one process using the same EXE for isolated PDFium, saw $($siblings.Count)" }
            if (![EditorReleaseWindow]::Close($p.Id) -or !$p.WaitForExit(10000) -or $p.ExitCode -ne 0) { throw 'Unclean shutdown' }
            foreach ($child in $siblings) { if (!$child.WaitForExit(3000)) { throw 'Orphaned worker' } }
            $records += $ms
            Write-Output "PASS $run document caption $ms ms / worker and host closed"
        } finally {
            if (!$p.HasExited) { $p.Kill() }
        }
    }
    $files=@(Get-ChildItem -LiteralPath $bin -Force)
    if ($files.Count -ne 1 -or $files[0].Name -cne $name) { throw 'Unexpected sidecar files' }
    if (!(Test-Path -LiteralPath (Join-Path $env:LOCALAPPDATA $brand.profile) -PathType Container)) { throw 'Profile path mismatch' }
    if ((Get-FileHash -LiteralPath $pdfPath).Hash -ne $original) { throw 'Source changed' }
    $info=[ordered]@{sha256=(Get-FileHash -LiteralPath $exe).Hash;length=$files[0].Length;captionMs=$records}
    $info|ConvertTo-Json|Set-Content -LiteralPath (Join-Path $work 'startup.json') -Encoding UTF8
    Write-Output "PASS one file in $bin"
} finally {
    $env:LOCALAPPDATA=$oldLocal
    $env:PDF_EDITOR_TEST_CASE=$oldCase
}
