#requires -Version 7.0
# Build a single Windows x64 executable. The selected brand is embedded at compile time.
[CmdletBinding()]
param(
    [ValidatePattern('^[a-z0-9_-]+$')][string] $Brand = 'maimai',
    [switch] $Offline,
    [switch] $Check,
    [switch] $UiTest,
    [string] $TestPdf = $env:PDF_EDITOR_TEST_PDF,
    [string] $OutputDirectory,
    [string] $Standard = $env:PDF_EDITOR_STANDARD,
    [string] $Mixed = $env:PDF_EDITOR_MIXED
)
$ErrorActionPreference='Stop'
function Invoke-EditorCargo {
    & cargo @args
    if ($LASTEXITCODE -ne 0) { throw "cargo $args failed ($LASTEXITCODE)" }
}
function Assert-EditorHash([string]$Path,[string]$Expected) {
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash -ne $Expected) {
        throw "Unexpected digest of $Path"
    }
}
$previous=@{}
foreach ($key in 'Path','CARGO_HOME','CARGO_NET_OFFLINE','CARGO_TARGET_DIR','CARGO_ENCODED_RUSTFLAGS','PDF_EDITOR_BRAND','PDF_EDITOR_STANDARD','PDF_EDITOR_MIXED') {
    $previous[$key]=[Environment]::GetEnvironmentVariable($key,'Process')
}
Push-Location -LiteralPath $PSScriptRoot
try {
    $Brand=$Brand.ToLowerInvariant()
    $brandFile=Join-Path $PSScriptRoot "brands\$Brand.json"
    $product=Get-Content -LiteralPath $brandFile -Raw -Encoding utf8 | ConvertFrom-Json
    $env:PDF_EDITOR_BRAND=$Brand
    if (!(Get-Command 'cargo.exe' -ErrorAction SilentlyContinue)) {
        throw 'Install Rust (x86_64-pc-windows-msvc) and the Visual Studio C++ build tools.'
    }
    if ($Offline) { $env:CARGO_NET_OFFLINE='true' }
    $target=Join-Path $PSScriptRoot 'target'
    $env:CARGO_TARGET_DIR=$target
    # Rust includes file!() paths in panic locations even with stripped symbols.
    # Encoded flags keep spaces in paths and override the flags in .cargo/config.toml.
    $cargoHome=if ($env:CARGO_HOME) { [IO.Path]::GetFullPath($env:CARGO_HOME) } else { Join-Path $HOME '.cargo' }
    $flags=if ($env:CARGO_ENCODED_RUSTFLAGS) { $env:CARGO_ENCODED_RUSTFLAGS -split [char]31 }
           elseif ($env:RUSTFLAGS) { $env:RUSTFLAGS -split ' ' }
           else { @('-C','target-feature=+crt-static') }
    $env:CARGO_ENCODED_RUSTFLAGS=(@($flags)+"--remap-path-prefix=$cargoHome=cargo"+"--remap-path-prefix=$PSScriptRoot=.") -join [char]31

    foreach ($line in (Get-Content -LiteralPath 'assets/reader-ocr.sha256')) {
        if ($line -cnotmatch '^([0-9a-f]{64})  ((?:src/)?[\w.-]+)$') {
            throw 'Invalid reader-ocr manifest.'
        }
        Assert-EditorHash (Join-Path 'vendor/reader-ocr' $Matches[2]) $Matches[1]
    }

    $pdfDir=Join-Path $target 'pdfium'
    $lib=Join-Path $pdfDir 'pdfium.lib'
    $sha='8c0436841454a637523c18d8d6408df7d317aad124e5d9238291f35b746d5684'
    if (!(Test-Path -LiteralPath $lib)) {
        [void][IO.Directory]::CreateDirectory($pdfDir)
        $download=Join-Path $pdfDir ("verified-"+[Guid]::NewGuid().ToString('N')+".tmp")
        if ($Offline) {
            throw "Missing static PDFium library at $lib."
        } else {
            Invoke-WebRequest -Uri 'https://github.com/kernoeb/pdfium-static/releases/download/chromium/8196/pdfium-windows-x64.lib' -OutFile $download -TimeoutSec 180
        }
        Assert-EditorHash $download $sha
        [IO.File]::Move($download,$lib)
    }
    Assert-EditorHash $lib $sha
    if (!$Standard) { $Standard=Join-Path $PSScriptRoot 'models/standard' }
    if (!$Mixed) { $Mixed=Join-Path $PSScriptRoot 'models\mixed-v1' }
    if (!(Test-Path -LiteralPath $Mixed -PathType Container)) {
        throw 'Provide the mixed-v1 folder (inference.onnx and inference.yml) with -Mixed.'
    }
    $env:PDF_EDITOR_STANDARD=(Resolve-Path -LiteralPath $Standard).Path
    $env:PDF_EDITOR_MIXED=(Resolve-Path -LiteralPath $Mixed).Path

    if ($Check) {
        $files=@('build.rs')+@(Get-ChildItem -LiteralPath '.\src' -Recurse -File -Filter '*.rs' | Select-Object -ExpandProperty FullName)
        & rustfmt --edition 2024 --config skip_children=true --check @files
        if ($LASTEXITCODE -ne 0) { throw 'Rust formatting check failed.' }
        & "$PSScriptRoot\notices.ps1" -Check
        Invoke-EditorCargo clippy --release --locked --all-targets --all-features '--' -D warnings
        Invoke-EditorCargo test --locked --release
    }
    $name=$product.executable+'.exe'
    $binary=Join-Path $target 'release\PdfEditor.exe'
    if ($UiTest) {
        if (!$TestPdf) { throw 'Set PDF_EDITOR_TEST_PDF to the eight-page BAL standard manual.' }
        Invoke-EditorCargo build --locked --release --features ui-test
        $probe=Join-Path $PSScriptRoot "test-work\instrumented-$Brand"
        [void][IO.Directory]::CreateDirectory($probe)
        Copy-Item -LiteralPath $binary -Destination "$probe\$name"
        & "$PSScriptRoot\tests\ui-smoke.ps1" -Exe "$probe\$name" -Pdf $TestPdf
    }
    # No test switches or test automation JS in the shipped binary.
    Invoke-EditorCargo build --release --locked
    $built=Get-Item -LiteralPath $binary
    $info=$built.VersionInfo
    $copyright=Get-Content -LiteralPath 'LICENSE' | Where-Object { $_.StartsWith('Copyright (c) ') }
    if ($info.OriginalFilename -cne $name -or $info.ProductName -cne $product.name -or
        $info.FileDescription -cne $product.name -or $info.LegalCopyright -cne $copyright) {
        throw 'Application resources or copyright do not match this build.'
    }
    $out=if ($OutputDirectory) { [IO.Path]::GetFullPath($OutputDirectory,$PSScriptRoot) } else { Join-Path $PSScriptRoot "out-$Brand" }
    [void][IO.Directory]::CreateDirectory($out)
    $dest=Join-Path $out $name
    $digest=(Get-FileHash -Algorithm SHA256 -LiteralPath $built.FullName).Hash
    if (!(Test-Path -LiteralPath $dest) -or (Get-FileHash -LiteralPath $dest).Hash -ne $digest) {
        Copy-Item -LiteralPath $built.FullName -Destination $dest
    }
    Assert-EditorHash $dest $digest
    Write-Output "$dest ($($built.Length) bytes)"
    Write-Output "SHA256 $digest"
} finally {
    foreach ($entry in $previous.GetEnumerator()) { [Environment]::SetEnvironmentVariable($entry.Key,$entry.Value,'Process') }
    Pop-Location
}
