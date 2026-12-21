[CmdletBinding()]
param([switch]$Package)

$ErrorActionPreference = 'Stop'
$root = [IO.Directory]::GetParent($PSScriptRoot).FullName
$target = Join-Path $root 'target'
$output = Join-Path $target 'wox'
$dist = Join-Path $output 'dist'
$archive = Join-Path $output 'wox.plugin.luxtranslate.wox'
$files = @('plugin.json', 'plugin.wasm', 'images/app.svg', 'LICENSE')
$pluginId = '263fa95c-db99-4dc8-be68-784b5ae421f8'

Push-Location -LiteralPath $root
try {
    $metadata = cargo metadata --format-version 1 --no-deps --locked
    if ($LASTEXITCODE -ne 0) { throw 'Cannot read Cargo package metadata.' }
    $crate = ($metadata | ConvertFrom-Json).packages | Where-Object { $_.name -ceq 'luxtranslate' }
    $version = $crate.version
    $manifest = Get-Content -LiteralPath (Join-Path $root 'plugin.json') -Raw -Encoding utf8 | ConvertFrom-Json
    if ($version -notmatch '^\d+\.\d+\.\d+$' -or $manifest.Version -cne $version) {
        throw 'The release version in Cargo.toml and plugin.json must match.'
    }
    if ($manifest.Id -cne $pluginId -or $manifest.Entry -cne 'plugin.wasm' -or $manifest.Runtime -ine 'wasm') {
        throw 'Unexpected LuxTranslate plugin ID, entry or runtime.'
    }

    # Override user target-dir settings so the artifact always comes from this build.
    cargo build --release --locked --target wasm32-wasip1 --target-dir $target
    if ($LASTEXITCODE -ne 0) { throw 'Cargo build failed.' }
    $binary = Join-Path $target 'wasm32-wasip1/release/luxtranslate.wasm'
    [void][IO.Directory]::CreateDirectory($output)
    $stage = Join-Path $output ('.build-' + [guid]::NewGuid().ToString('N'))
    $fresh = Join-Path $stage 'dist'
    $zipPath = Join-Path $stage 'plugin.zip'
    $previous = Join-Path $stage 'previous'
    [void][IO.Directory]::CreateDirectory((Join-Path $fresh 'images'))
    $promoted = $false
    try {
        # Stage and archive the same whitelist; never enumerate a previous dist.
        foreach ($name in $files) {
            $source = if ($name -eq 'plugin.wasm') { $binary } else { Join-Path $root $name }
            $destination = Join-Path $fresh $name
            [IO.File]::Copy($source, $destination)
            if ((Get-Item -LiteralPath $destination).Length -eq 0) { throw "Empty build artifact: $name" }
        }
        $staged = Get-Content -LiteralPath (Join-Path $fresh 'plugin.json') -Raw -Encoding utf8 | ConvertFrom-Json
        if ($staged.Version -cne $version -or $staged.Id -cne $pluginId -or $staged.Entry -cne 'plugin.wasm' -or $staged.Runtime -ine 'wasm') {
            throw 'Manifest changed during build.'
        }
        if ($Package) {
            Add-Type -AssemblyName System.IO.Compression.FileSystem
            $zip = [IO.Compression.ZipFile]::Open($zipPath, 'Create')
            try {
                foreach ($name in $files) {
                    [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, (Join-Path $fresh $name), $name, 'Optimal')
                }
            } finally {
                $zip.Dispose()
            }
        }

        if (Test-Path -LiteralPath $dist) {
            $info = Get-Item -LiteralPath $dist -Force
            if (-not $info.PSIsContainer -or ($info.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                throw "Refusing to replace unrelated dist: $dist"
            }
            $old = Get-Content -LiteralPath (Join-Path $dist 'plugin.json') -Raw -Encoding utf8 | ConvertFrom-Json
            if ($old.Id -cne $pluginId -or $old.Entry -cne 'plugin.wasm') {
                throw "Refusing to replace unrelated dist: $dist"
            }
            [IO.Directory]::Move($dist, $previous)
        }
        try {
            [IO.Directory]::Move($fresh, $dist)
            if ($Package) {
                if ([IO.File]::Exists($archive)) {
                    [IO.File]::Replace($zipPath, $archive, (Join-Path $stage 'previous.wox'))
                } else {
                    [IO.File]::Move($zipPath, $archive)
                }
            }
            $promoted = $true
        } catch {
            if ([IO.Directory]::Exists($dist) -and -not [IO.Directory]::Exists($fresh)) {
                [IO.Directory]::Move($dist, $fresh)
            }
            if ([IO.Directory]::Exists($previous)) { [IO.Directory]::Move($previous, $dist) }
            throw
        }
    } finally {
        # Preserve the recovery directory if a rollback itself failed.
        if (($promoted -or -not [IO.Directory]::Exists($previous)) -and
            [IO.Path]::GetDirectoryName([IO.Path]::GetFullPath($stage)) -eq $output) {
            Remove-Item -LiteralPath $stage -Recurse -Force
        }
    }
    Write-Host "Built LuxTranslate $version at $dist"
    if ($Package) { Write-Host "Packaged LuxTranslate at $archive" }
} finally {
    Pop-Location
}
