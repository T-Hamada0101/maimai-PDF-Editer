#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $Exe,
    [Parameter(Mandatory)][string] $Pdf,
    [string] $OutputDirectory,
    [string] $Supplement,
    [string] $TechPdf,
    [string] $FigurePdf,
    [string] $CatalogPdf,
    [string] $ProtectedPdf,
    [string] $ProtectedFixture,
    [string] $LegacyOcr,
    [string] $OcrRegressionPython,
    [string] $SafetyFixtures,
    [switch] $SafetyOnly,
    [switch] $MixedAll,
    [switch] $Virtual,
    [string] $LargePdf,
    [switch] $NavigationOnly,
    [switch] $GuiBridgeOnly
)
$ErrorActionPreference='Stop'
if ($NavigationOnly -and $GuiBridgeOnly) { throw 'Choose one test subset.' }
$exePath=(Resolve-Path -LiteralPath $Exe).Path
$source=(Resolve-Path -LiteralPath $Pdf).Path
$second=if ($Supplement) { (Resolve-Path -LiteralPath $Supplement).Path }
$project=Split-Path -Parent $PSScriptRoot
if (!$OutputDirectory) {
    $OutputDirectory=Join-Path $project ('test-work\smoke-'+(Get-Date -Format 'yyyyMMdd-HHmmss'))
}
$OutputDirectory=[IO.Path]::GetFullPath($OutputDirectory)
[void][IO.Directory]::CreateDirectory($OutputDirectory)
$previous=@{}
foreach ($key in 'PDF_EDITOR_TEST_PROFILE','PDF_EDITOR_TEST_SIZE','PDF_EDITOR_TEST_CASE') {
    $previous[$key]=[Environment]::GetEnvironmentVariable($key,'Process')
}
function Invoke-EditorTest([string]$Name,[string]$Size,[string]$Kind,[string]$Document=$source) {
    if ($NavigationOnly -and $Kind -notin @(
        'navigation','grid-edits','large-pages','tabs','grid-readers','interaction','search-catalog'
    )) { return }
    $hash=(Get-FileHash -LiteralPath $Document).Hash
    $dir=Join-Path $OutputDirectory $Name
    if (Test-Path -LiteralPath $dir) { throw "Choose a fresh test directory: $dir" }
    [void][IO.Directory]::CreateDirectory($dir)
    if ($Kind -eq 'ocr-check-inactive') {
        Copy-Item -LiteralPath (Join-Path $OutputDirectory 'ocr-save\full.pdf') -Destination (Join-Path $dir 'full.pdf')
    }
    $env:PDF_EDITOR_TEST_PROFILE=$dir
    $env:PDF_EDITOR_TEST_SIZE=$Size
    $env:PDF_EDITOR_TEST_CASE=$Kind
    $params=switch ($Kind) {
        'worker' { '--check-worker "'+$Document+'" "'+$dir+'"' }
        'catalog-boxes' { '--check-images "'+$Document+'" 4' }
        'artwork-boxes' { '--check-artwork "'+$Document+'" all' }
        'chair-copy' { '--check-artwork "'+$Document+'" 6 chair.png' }
        'tabs' {
            $broken=Join-Path $dir 'broken.pdf'
            [IO.File]::WriteAllText($broken,'Deliberately invalid PDF for the drop test.')
            $tabFiles=@($Document,$catalog,(Resolve-Path -LiteralPath $ProtectedPdf).Path,$broken)
            $tabHashes=@($tabFiles | ForEach-Object { (Get-FileHash -LiteralPath $_).Hash })
            '"'+($tabFiles -join '" "')+'"'
        }
        'home' { '--ui-home' }
        default { '"'+$Document+'"' }
    }
    $p=Start-Process -FilePath $exePath -WindowStyle Hidden -ArgumentList $params -PassThru -WorkingDirectory $dir -RedirectStandardOutput "$dir\stdout.txt" -RedirectStandardError "$dir\stderr.txt"
    if (!$p.WaitForExit(150000)) {
        if (!$p.HasExited) { $p.Kill() }
        throw "UI test timed out: $Name"
    }
    $p.WaitForExit()
    if ($p.ExitCode -ne 0) {
        Get-Content -LiteralPath "$dir\stderr.txt" -Tail 10 -Encoding utf8
        throw "Editor test failed: $Name, exit $($p.ExitCode)"
    }
    if ($Kind -eq 'catalog-boxes') {
        $rows=Get-Content -LiteralPath "$dir\stdout.txt" -Encoding utf8
        if ($rows.Count -ne 141) { throw 'Unexpected page count in catalog' }
        $sample=ConvertFrom-Json -InputObject $rows[3]
        if ($sample.images.Count -ne 14 -or $sample.copies.Count -ne 12 -or
            ($sample.copies | Where-Object { $_.ink -lt 1 })) { throw 'Unexpected images in spread' }
    } elseif ($Kind -eq 'artwork-boxes') {
        $rows=Get-Content -LiteralPath "$dir\stdout.txt" -Encoding utf8
        if ($rows.Count -ne 141) { throw 'Incomplete artwork report' }
        $sample=ConvertFrom-Json -InputObject $rows[5]
        if ($sample.page -ne 6 -or $sample.visible.image -ne 16 -or $sample.visible.path -lt 1000 -or
            $sample.visible.text -lt 800 -or $sample.visible.form -lt 16) { throw 'Check placement types on page six' }
        $art=@($sample.boxes | Where-Object { $_[0] -lt 483 -and $_[2] -gt 272 -and $_[1] -lt 387 -and $_[3] -gt 247 })
        if ($art.Count -ne 1) { throw 'Chair split into multiple figures' }
    } elseif ($Kind -eq 'chair-copy') {
        $sample=Get-Content -LiteralPath "$dir\stdout.txt" -Encoding utf8 | ConvertFrom-Json
        if ($sample.copy.w -lt 1070 -or $sample.copy.h -lt 730 -or
            !(Test-Path -LiteralPath "$dir\chair.png")) { throw 'Missing chair rendering' }
    } elseif ($Kind -eq 'worker') {
        Get-Content -LiteralPath "$dir\stdout.txt" -Encoding utf8
        if (!(Test-Path -LiteralPath "$dir\searchable.pdf")) { throw 'Missing searchable PDF' }
    } else {
        $log=Get-Content -Raw -LiteralPath "$dir\events.log" -Encoding utf8
        if (!$log.Contains('  done') -or $log.Contains('FAIL')) { throw "Incomplete UI check $Name" }
        $captures=@(Get-ChildItem -LiteralPath $dir -Filter 'ui-*.png')
        if ($Kind -eq 'full' -and $captures.Count -lt 10) { throw 'Screenshots missing' }
        if ($Kind -eq 'protected-ocr' -and $captures.Count) { throw 'Unexpected screenshot of protected PDF' }
        if ($Kind -eq 'protected-fixture' -and $captures.Count -ne 2) { throw 'Missing review screenshots' }
        if ($Kind -eq 'gui-bridge') {
            if ($Name -eq 'gui-bridge-protected') {
                if (!$log.Contains('bridge protected document denied') -or $captures.Count) {
                    throw 'Protected tab was not rejected before sharing'
                }
            } elseif (!$log.Contains('bridge OCR, detach and tab-close revoke') -or $captures.Count -ne 2) {
                throw 'Incomplete GUI to MCP test'
            }
        }
        if ($Kind -eq 'tabs') {
            if (!$log.Contains('tabs passed') -or $captures.Count -lt 2) { throw 'Incomplete tab test' }
            for ($i=0; $i -lt $tabFiles.Count; $i++) {
                if ((Get-FileHash -LiteralPath $tabFiles[$i]).Hash -ne $tabHashes[$i]) { throw 'A dropped file has changed' }
            }
        }
        if ($Kind -eq 'layout-export') {
            $files=@(Get-ChildItem -LiteralPath $dir -Filter 'export-*.*')
            if (@($files | Where-Object Extension -eq '.txt').Count -ne 1 -or
                @($files | Where-Object Extension -eq '.pptx').Count -ne 2 -or
                @($files | Where-Object Extension -eq '.html').Count -ne 1) { throw 'Missing layout export' }
        }
        if ($Kind -eq 'export-ocr') {
            $files=@(Get-ChildItem -LiteralPath $dir -Filter 'export-*.html' | Sort-Object { [int]$_.BaseName.Split('-')[1] })
            if ($files.Count -ne 4) { throw 'Expected four HTML exports' }
            $counts=0,6,6,0
            for ($i=0; $i -lt $files.Count; $i++) {
                $html=[IO.File]::ReadAllText($files[$i].FullName)
                if ([regex]::Matches($html,'<section ').Count -ne 1 -or !$html.Contains('<section id="p5">') -or
                    [regex]::Matches($html,'data:image/png;base64,').Count -ne $counts[$i]) { throw "Unexpected page or images in $($files[$i].Name)" }
                $body=[regex]::Replace($html,'<figure>.*?</figure>','')
                if ($i % 2 -eq 0) { $reference=$body }
                elseif ($body -cne $reference) { throw 'Toggling images changed the exported text' }
            }
        }
        if (($Kind -eq 'all-ocr' -or $Kind -like 'mixed-*') -and !(Test-Path -LiteralPath "$dir\all-ocr.pdf")) { throw 'Missing OCR result' }
        if ($Kind -eq 'virtual' -and !(Test-Path -LiteralPath "$dir\virtual-booklet.pdf")) { throw 'Missing print result' }
    }
    if ((Get-FileHash -LiteralPath $Document).Hash -ne $hash) { throw 'The input has changed' }
    Write-Output "PASS $Name"
}
try {
    if ($SafetyOnly -and !$SafetyFixtures) { throw 'Generate fixtures with tests/safety-fixture.py and specify -SafetyFixtures.' }
    if ($SafetyFixtures) {
        Invoke-EditorTest 'safety' '1376x888' 'safety' (Join-Path $SafetyFixtures 'links.pdf')
        Invoke-EditorTest 'safety-review' '920x620' 'safety-review' (Join-Path $SafetyFixtures 'review.pdf')
        Invoke-EditorTest 'safety-cancel' '920x620' 'safety-cancel' (Join-Path $SafetyFixtures 'review.pdf')
        if ($SafetyOnly) { return }
    }
    Invoke-EditorTest 'gui-bridge' '1376x888' 'gui-bridge'
    if ($ProtectedPdf) {
        Invoke-EditorTest 'gui-bridge-protected' '1152x760' 'gui-bridge' (Resolve-Path -LiteralPath $ProtectedPdf).Path
    }
    if ($GuiBridgeOnly) {
        Write-Output "Results $OutputDirectory"
        return
    }
    Invoke-EditorTest 'worker' '1376x888' 'worker'
    Invoke-EditorTest 'home' '1152x760' 'home'
    Invoke-EditorTest 'navigation' '920x620' 'navigation'
    Invoke-EditorTest 'grid-edits' '920x620' 'grid-edits'
    Invoke-EditorTest 'clipped-text' '1100x740' 'clipped-text' (Join-Path $project 'manual\demo.pdf')
    if ($LargePdf) { Invoke-EditorTest 'large-pages' '1024x688' 'large-pages' (Resolve-Path -LiteralPath $LargePdf).Path }
    Invoke-EditorTest 'background' '1376x888' 'background'
    Invoke-EditorTest 'ocr-save' '920x620' 'ocr-save'
    foreach ($case in 'cache','omission') {
        Invoke-EditorTest "ocr-check-$case" '1100x740' "ocr-check-$case" (Join-Path $project 'manual\demo.pdf')
    }
    if ($OcrRegressionPython -and !$NavigationOnly) {
        $scan=Join-Path $OutputDirectory 'worker\extracted.pdf'
        foreach ($case in 'model','scope','clear','split','empty','inactive') {
            Invoke-EditorTest "ocr-check-$case" '1100x740' "ocr-check-$case" $scan
        }
        Invoke-EditorTest 'ocr-check-manual' '1100x740' 'ocr-check-manual' (Join-Path $OutputDirectory 'ocr-save\full.pdf')
        $generator=Join-Path $PSScriptRoot 'ocr-fixtures.py'
        & $OcrRegressionPython -B $generator make $OutputDirectory
        if ($LASTEXITCODE) { throw 'Failed to create OCR regression fixtures' }
        foreach ($case in 'tokens','ambiguous','narrow','tail','nohint') {
            Invoke-EditorTest "ocr-check-$case" '1100x740' "ocr-check-$case" (Join-Path $OutputDirectory "$case.pdf")
        }
        & $OcrRegressionPython -B $generator check $OutputDirectory
        if ($LASTEXITCODE) { throw 'OCR regression PDF verification failed' }
    }
    Invoke-EditorTest 'normal' '1376x888' 'full'
    Invoke-EditorTest 'small' '920x620' 'full'
    if ($ProtectedPdf) { Invoke-EditorTest 'protected-ocr' '1152x760' 'protected-ocr' (Resolve-Path -LiteralPath $ProtectedPdf).Path }
    if ($ProtectedFixture) { Invoke-EditorTest 'protected-fixture' '920x620' 'protected-fixture' (Resolve-Path -LiteralPath $ProtectedFixture).Path }
    if ($TechPdf) { Invoke-EditorTest 'mixed-tech' '1376x888' 'mixed-tech' (Resolve-Path -LiteralPath $TechPdf).Path }
    if ($FigurePdf) { Invoke-EditorTest 'mixed-figure' '1376x888' 'mixed-figure' (Resolve-Path -LiteralPath $FigurePdf).Path }
    if ($CatalogPdf) {
        $catalog=(Resolve-Path -LiteralPath $CatalogPdf).Path
        if ($ProtectedPdf) {
            Invoke-EditorTest 'tabs' '1376x888' 'tabs'
            Invoke-EditorTest 'tabs-small' '920x620' 'tabs'
        }
        Invoke-EditorTest 'grid-readers' '1376x888' 'grid-readers' $catalog
        Invoke-EditorTest 'interaction' '1376x888' 'interaction' $catalog
        Invoke-EditorTest 'interaction-small' '920x620' 'interaction' $catalog
        Invoke-EditorTest 'search-catalog' '1376x888' 'search-catalog' $catalog
        Invoke-EditorTest 'export-ocr' '1376x888' 'export-ocr' $catalog
        Invoke-EditorTest 'layout-export' '1376x888' 'layout-export' $catalog
        Invoke-EditorTest 'layout-small' '920x620' 'layout-export' $catalog
        Invoke-EditorTest 'catalog-boxes' '1380x940' 'catalog-boxes' $catalog
        Invoke-EditorTest 'artwork-boxes' '1380x940' 'artwork-boxes' $catalog
        Invoke-EditorTest 'chair-copy' '1380x940' 'chair-copy' $catalog
        Invoke-EditorTest 'catalog' '1380x940' 'image-catalog-4' $catalog
        Invoke-EditorTest 'catalog-small' '1024x688' 'image-catalog-4' $catalog
        Invoke-EditorTest 'artwork' '1380x940' 'artwork-catalog' $catalog
        Invoke-EditorTest 'artwork-small' '1024x688' 'artwork-catalog' $catalog
        Invoke-EditorTest 'text-boxes' '1380x1000' 'text-catalog' $catalog
        Invoke-EditorTest 'text-boxes-small' '1024x688' 'text-catalog' $catalog
    }
    if ($MixedAll) {
        Invoke-EditorTest 'mixed-all' '1376x888' 'mixed-all'
        Invoke-EditorTest 'background-all' '1376x888' 'background-all'
    }
    if ($LegacyOcr) { Invoke-EditorTest 'mixed-legacy' '1376x888' 'all-ocr' (Resolve-Path -LiteralPath $LegacyOcr).Path }
    if ($second) {
        Invoke-EditorTest 'ocr-bal-1' '1376x888' 'all-ocr'
        Invoke-EditorTest 'ocr-bal-2' '1376x888' 'all-ocr' $second
    }
    if ($Virtual) { Invoke-EditorTest 'virtual' '1376x888' 'virtual' }
    Write-Output "Results $OutputDirectory"
} finally {
    foreach ($entry in $previous.GetEnumerator()) { [Environment]::SetEnvironmentVariable($entry.Key,$entry.Value,'Process') }
}
