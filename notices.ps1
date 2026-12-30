#requires -Version 7.0
# Reproduce the short dependency catalogue and full license texts from locked crates.
[CmdletBinding()]
param([switch] $Check)
$ErrorActionPreference='Stop'
Push-Location -LiteralPath $PSScriptRoot
try {
    $meta = & cargo metadata --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc
    if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed' }
    $packages = ($meta | ConvertFrom-Json).packages | Where-Object { $_.source } | Sort-Object name,version
    $text = [System.Text.StringBuilder]::new()
    [void]$text.AppendLine('Rust dependencies (x86_64-pc-windows-msvc)')
    $groups = [ordered]@{}
    foreach ($dep in $packages) {
        $id = "$($dep.name) $($dep.version)"
        [void]$text.AppendLine("$id    $($dep.license)")
        $dir = Split-Path -Parent $dep.manifest_path
        $files = @(Get-ChildItem -LiteralPath $dir -File | Where-Object Name -Match '^(LICEN[SC]E|COPYING|NOTICE|UNLICENSE)([-._].*)?$' | Sort-Object Name)
        if ($files.Count -eq 0) {
            # The rten crates use the Apache license printed in the in-app notices.
            if ($dep.name -match '^rten(-|$)' -and $dep.license -match 'Apache-2.0') {
                [void]$text.AppendLine('    Apache License, Version 2.0 (see above).')
                continue
            }
            # The crate archive omits this license. Match the exact versions retained locally.
            if ($dep.name -match '^webview2-com') {
                $license=Get-Content -LiteralPath 'assets\WEBVIEW2-COM-LICENSE.txt' -Encoding utf8
                if ($id -cnotin ($license[0] -split ', ')) { throw "Missing $id license" }
                $body=($license[1..($license.Count-1)] -join "`n").Trim()
                $groups[$body] = @($groups[$body]) + $id
                continue
            }
            throw "No license file found for $id"
        }
        foreach ($f in $files) {
            $body = [IO.File]::ReadAllText($f.FullName).Replace("`r",'').Trim()
            if (!$body -or $body.Contains([char]0)) { throw "Unreadable license $id" }
            if (!$groups.Contains($body)) { $groups[$body] = @() }
            $groups[$body] += $id
        }
    }
    foreach ($item in $groups.GetEnumerator()) {
        [void]$text.AppendLine()
        [void]$text.AppendLine(('-' * 72))
        [void]$text.AppendLine((($item.Value | Where-Object { $_ }) -join ', '))
        [void]$text.AppendLine($item.Key)
    }
    $path = Join-Path $PSScriptRoot 'assets\RUST-NOTICES.txt'
    $expected = $text.ToString().Replace("`r",'')
    if ($Check) {
        if ([IO.File]::ReadAllText($path).Replace("`r",'') -cne $expected) { throw 'Regenerate notices with .\notices.ps1 and review the changes.' }
    } else {
        [IO.File]::WriteAllText($path,$expected,[Text.UTF8Encoding]::new($false))
    }
    Write-Output "Generated or checked $($packages.Count) locked dependency entries."
} finally { Pop-Location }
