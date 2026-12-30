#requires -Version 7.0
# Use only the --features ui-test build and synthetic print-fixtures.py inputs.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $Exe,
    [Parameter(Mandatory)][string] $Fixtures,
    [Parameter(Mandatory)][string] $OutputDirectory,
    [ValidateSet('note','pages','print','blocked','all','content','copy','small','dialog')]
    [string[]] $Cases=@('all','note','content','pages','print','blocked','copy','small','dialog')
)
$ErrorActionPreference='Stop'
$program=(Resolve-Path -LiteralPath $Exe).Path
$inputs=(Resolve-Path -LiteralPath $Fixtures).Path
$initial=@{}
foreach ($key in 'PDF_EDITOR_TEST_CASE','PDF_EDITOR_TEST_SIZE','PDF_EDITOR_TEST_PROFILE') {
    $initial[$key]=[Environment]::GetEnvironmentVariable($key,'Process')
}
if ($Cases -contains 'dialog' -and !('PrintTestDialog' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class PrintTestDialog {
    [DllImport("user32.dll", CharSet=CharSet.Unicode)]
    static extern IntPtr FindWindowExW(IntPtr parent, IntPtr previous, string cls, string title);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint process);
    [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr h,int id);
    [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr h,uint msg,IntPtr w,IntPtr l);
    public static bool Decline(int pid) {
        IntPtr h = IntPtr.Zero;
        while((h=FindWindowExW(IntPtr.Zero,h,"#32770","印刷の確認"))!=IntPtr.Zero){
            GetWindowThreadProcessId(h, out uint process);
            if(process!=pid)continue;
            var no=GetDlgItem(h,7);
            if(no!=IntPtr.Zero)return PostMessageW(h,273,(IntPtr)7,no);
        }
        return false;
    }
}
'@
}
try {
    foreach ($case in $Cases) {
        $name=switch($case){'small'{'all'} 'dialog'{'note'} default{$case}}
        $source=Join-Path $inputs "$name.pdf"
        $before=(Get-FileHash -LiteralPath $source).Hash
        $dir=Join-Path $OutputDirectory $case
        if(Test-Path -LiteralPath $dir){throw "Choose a new output directory. Already exists $dir"}
        $dir=[IO.Directory]::CreateDirectory($dir).FullName
        $env:PDF_EDITOR_TEST_PROFILE=$dir
        $env:PDF_EDITOR_TEST_CASE=if($case -eq 'dialog'){'print-dialog'}else{'print-only'}
        $env:PDF_EDITOR_TEST_SIZE=if($case -eq 'small'){'920x620'}else{'1376x888'}
        $p=Start-Process -FilePath $program -ArgumentList ('"'+$source+'"') -PassThru -WindowStyle Hidden -WorkingDirectory $dir -RedirectStandardOutput "$dir\stdout.txt" -RedirectStandardError "$dir\stderr.txt"
        $declined=$false
        if($case -eq 'dialog'){
            for($i=0;$i -lt 200 -and !$p.HasExited;$i++){
                if([PrintTestDialog]::Decline($p.Id)){$declined=$true;break}
                Start-Sleep -Milliseconds 75
            }
        }
        if(!$p.WaitForExit(75000)){
            if(!$p.HasExited){$p.Kill()}
            Get-Content -LiteralPath "$dir\events.log" -Tail 12
            throw "Timed out on $case"
        }
        $p.WaitForExit()
        $log=Get-Content -LiteralPath "$dir\events.log" -Raw -Encoding UTF8
        if($p.ExitCode -ne 0 -or !$log.Contains('  done') -or $log -match '  fail:'){
            Get-Content -LiteralPath "$dir\events.log" -Tail 17
            Get-Content -LiteralPath "$dir\stderr.txt" -Tail 6
            throw "Print test failed on $case"
        }
        if($case -eq 'dialog' -and !$declined){throw 'The print confirmation did not appear'}
        if($case -in 'all','small','print' -and !$log.Contains('print stream ')){throw 'Missing print raster stream'}
        if((Get-FileHash -LiteralPath $source).Hash -ne $before){throw 'Original PDF changed'}
        if(Get-ChildItem -LiteralPath $dir -File | Where-Object { $_.Name -notmatch '^(events\.log|std(out|err)\.txt|ui-[a-z0-9-]+\.png)$' }){
            throw 'Unexpected output or staging file'
        }
        Write-Output "PASS $case  $($env:PDF_EDITOR_TEST_SIZE)"
    }
} finally {
    foreach($key in $initial.Keys){[Environment]::SetEnvironmentVariable($key,$initial[$key],'Process')}
}
