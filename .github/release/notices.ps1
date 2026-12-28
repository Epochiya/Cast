# Writes THIRD_PARTY_LICENSES.txt for the zip and the installer, from what is in the build itself:
# - AI models: the table in models/README.md (file, source, license);
# - Rust crates: `cargo metadata` (the crates cast-cli and cast-app really link on Windows x64,
#   no build or dev dependencies), with each crate's own LICENSE/COPYING/NOTICE files;
# - the JavaScript compiled into CastApp.exe's UI: ui/package.json's dependencies plus the Svelte
#   runtime, with their LICENSE files from ui/node_modules;
# - the fonts under ui/src, with the license file next to them (a font without one fails the build);
# - packages that ship no license file get the standard text from .github/release/licenses.
# No extra tool to install: it needs only cargo, after a build, and npm install in ui/.
param([Parameter(Mandatory)][string]$OutFile)
$ErrorActionPreference = 'Stop'

$sb = [System.Text.StringBuilder]::new()
function Add([string]$line = '') { [void]$sb.AppendLine($line) }
function Rule { Add ('=' * 78) }

# Packages without a license file: { owner, license, authors }.
$noFile = [System.Collections.Generic.List[object]]::new()
function Add-NoFile([string]$owner, [string]$license, [string]$authors) {
    $noFile.Add([pscustomobject]@{ Owner = $owner; License = $license; Authors = $authors })
}

# Identical license texts are printed once, with every package that ships them.
$texts = [ordered]@{}
function Add-Text([string]$owner, [string]$path, [string]$text = '') {
    if (-not $text) { $text = Get-Content -LiteralPath $path -Raw }
    $text = ($text -replace "`r`n", "`n").Trim()
    if (-not $text) { return }
    if (-not $texts.Contains($text)) { $texts[$text] = [System.Collections.Generic.List[string]]::new() }
    $texts[$text].Add(($path ? "$owner ($(Split-Path $path -Leaf))" : $owner))
}
function Get-LicenseFiles([string]$dir) {
    Get-ChildItem -LiteralPath $dir -File | Where-Object { $_.Name -match '^(licen[cs]e|copying|notice|copyright|unlicense)' }
}

Add 'Cast - third-party notices'
Add 'Cast includes the following third-party components. Their licenses follow.'
Add 'VB-CABLE (VB-Audio Software, www.vb-cable.com) is not included; it is installed separately.'
Add

# --- Models ---
Rule
Add 'AI MODELS (models\)'
Rule
$source = ''
foreach ($row in Get-Content models/README.md | Where-Object { $_ -match '^\|\s*`' }) {
    $cells = $row.Trim().Trim('|').Split('|') | ForEach-Object { $_.Trim() }
    $file = $cells[0] -replace '`', ''
    if ($cells[2] -ne 'same') { $source = $cells[2] -replace '\[([^\]]+)\]\(([^)]+)\)', '$1 <$2>' -replace '`', '' }
    Add "$file"
    Add "    source:  $source"
    Add "    license: $($cells[3])"
    if ($cells[3] -match "^Apache-2\.0") { Add-Text "$file (model)" "" (Get-Content (Join-Path $PSScriptRoot "licenses/Apache-2.0.txt") -Raw) }
}
Add 'CC BY 4.0 text: https://creativecommons.org/licenses/by/4.0/legalcode'
Add 'DeepFilterNet license texts: see the deep_filter crate below (same repository).'
Add 'RNNoise weights are built into the nnnoiseless crate (listed below).'
# License files shipped next to a model (models\LICENSE-<name>.txt) go into the texts below.
foreach ($f in Get-ChildItem models -Filter 'LICENSE-*.txt' -File) {
    $model = $f.BaseName -replace '^LICENSE-', ''
    Add "Full license text of the $model model: models\$($f.Name) (also below)."
    Add-Text "$model model" $f.FullName
}
Add

# --- Rust crates ---
$meta = cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json
if ($LASTEXITCODE) { throw 'cargo metadata failed' }
$packages = @{}
foreach ($p in $meta.packages) { $packages[$p.id] = $p }
$nodes = @{}
foreach ($n in $meta.resolve.nodes) { $nodes[$n.id] = $n }
$members = [System.Collections.Generic.HashSet[string]]::new([string[]]$meta.workspace_members)

$roots = $meta.packages | Where-Object { $members.Contains($_.id) -and $_.name -in 'cast-cli', 'cast-app' }
$seen = [System.Collections.Generic.HashSet[string]]::new()
$queue = [System.Collections.Generic.Queue[string]]::new()
foreach ($r in $roots) { [void]$seen.Add($r.id); $queue.Enqueue($r.id) }
while ($queue.Count) {
    foreach ($d in $nodes[$queue.Dequeue()].deps) {
        # Normal dependencies only: build scripts and tests are not shipped.
        if (-not ($d.dep_kinds | Where-Object { $null -eq $_.kind })) { continue }
        if ($seen.Add($d.pkg)) { $queue.Enqueue($d.pkg) }
    }
}
$crates = $seen | Where-Object { -not $members.Contains($_) } | ForEach-Object { $packages[$_] } |
    Sort-Object name, version

Rule
Add "RUST CRATES ($($crates.Count))"
Rule
Add 'Crates under MPL-2.0 are used unmodified. Their source code is at'
Add 'https://crates.io/crates/<name>/<version> and at the repository shown next to them.'
Add
foreach ($c in $crates) {
    $license = if ($c.license) { $c.license } elseif ($c.license_file) { "see $($c.license_file)" } else { 'not stated' }
    $repo = if ($c.repository) { "  $($c.repository)" } else { '' }
    Add "$($c.name) $($c.version): $license$repo"
    $dir = Split-Path $c.manifest_path
    $files = @(Get-LicenseFiles $dir)
    if ($c.license_file) {
        $extra = Join-Path $dir $c.license_file
        if ((Test-Path -LiteralPath $extra) -and -not ($files.FullName -contains (Resolve-Path $extra).Path)) { $files += Get-Item -LiteralPath $extra }
    }
    if (-not $files) { Add-NoFile "$($c.name) $($c.version)" $license ($c.authors -join ', ') }
    foreach ($f in $files) { Add-Text "$($c.name) $($c.version)" $f.FullName }
}
Add

# --- JavaScript in the UI ---
$ui = Get-Content ui/package.json -Raw | ConvertFrom-Json
$js = @($ui.dependencies.PSObject.Properties.Name) + 'svelte'
$svelte = Get-Content ui/node_modules/svelte/package.json -Raw | ConvertFrom-Json
if ($svelte.dependencies) { $js += $svelte.dependencies.PSObject.Properties.Name }
Rule
Add 'JAVASCRIPT IN THE APP UI (bundled into CastApp.exe)'
Rule
foreach ($name in $js | Sort-Object -Unique) {
    $dir = "ui/node_modules/$name"
    if (-not (Test-Path "$dir/package.json")) { continue }
    $pkg = Get-Content "$dir/package.json" -Raw | ConvertFrom-Json
    Add "$name $($pkg.version): $($pkg.license)"
    $files = @(Get-LicenseFiles $dir)
    if (-not $files) {
        $author = if ($pkg.author -is [string]) { $pkg.author } else { $pkg.author.name }
        Add-NoFile "$name $($pkg.version)" $pkg.license $author
    }
    foreach ($f in $files) { Add-Text "$name $($pkg.version)" $f.FullName }
}
Add

# --- Fonts ---
$fonts = @(Get-ChildItem ui/src, ui/public -Recurse -File -Include *.woff2, *.woff, *.ttf, *.otf -ErrorAction SilentlyContinue)
if ($fonts) {
    Rule
    Add 'FONTS IN THE APP UI (bundled into CastApp.exe)'
    Rule
    foreach ($dir in $fonts | Group-Object DirectoryName) {
        $files = @(Get-ChildItem -LiteralPath $dir.Name -File | Where-Object { $_.Name -match '^(ofl|licen[cs]e)' })
        if (-not $files) { throw "fonts in $($dir.Name) have no OFL/LICENSE file next to them" }
        $names = $dir.Group.Name -join ', '
        Add "$names"
        foreach ($f in $files) {
            Get-Content -LiteralPath $f.FullName | Where-Object { $_ -match '^Copyright \d{4} ' } | ForEach-Object { Add "    $_" }
            Add-Text "fonts: $names" $f.FullName
        }
        Add '    license: SIL Open Font License 1.1'
    }
    Add
}

# --- Compiled into the exes without being a package of its own ---
Rule
Add 'OTHER'
Rule
Add 'Microsoft WebView2 loader (linked into CastApp.exe through webview2-com-sys): BSD-style, Microsoft Corporation'
Add-Text 'Microsoft WebView2 SDK' (Join-Path $PSScriptRoot 'licenses/webview2-sdk.txt')
Add 'Shader functions in the opening (ui/src/lib/intro.js, compiled into CastApp.exe), adapted, MIT:'
Add '    "Hash without Sine" by David Hoskins  https://www.shadertoy.com/view/4djSRW'
Add '    Catmull-Rom texture filter by MJP  https://gist.github.com/TheRealMJP/c83b8c0f46b63f3a88a5986f4fa982b1'
$mit = Get-Content (Join-Path $PSScriptRoot 'licenses/MIT.txt') -Raw
Add-Text 'Hash without Sine (opening)' '' ($mit -replace '\[year\],? \[fullname\]', '2014 David Hoskins')
Add-Text 'Catmull-Rom filter (opening)' '' ($mit -replace '\[year\],? \[fullname\]', '2019 MJP')
Add

# --- Packages without a license file: standard text of the license they state ---
if ($noFile.Count) {
    Add 'These packages ship no license file; the standard text of their stated license is below:'
    foreach ($p in $noFile) {
        Add "  $($p.Owner): $($p.License)$(if ($p.Authors) { " ($($p.Authors))" })"
        # "A AND B" needs both texts; of "A OR B" (or the older "A/B") one is enough.
        foreach ($part in $p.License -split '\s+AND\s+') {
            $ids = $part -split '\s+OR\s+|/' | ForEach-Object { $_.Trim(' ()') }
            $id = $ids | Where-Object { Test-Path (Join-Path $PSScriptRoot "licenses/$_.txt") } | Select-Object -First 1
            if (-not $id) { Write-Host "::warning::no license text for $($p.Owner) ($part): add .github/release/licenses/<SPDX id>.txt"; continue }
            $text = Get-Content (Join-Path $PSScriptRoot "licenses/$id.txt") -Raw
            $who = if ($p.Authors) { $p.Authors } else { "the $($p.Owner) authors" }
            Add-Text $p.Owner '' ($text -replace '\[year\],? \[fullname\]', $who)
        }
    }
    Add
}


# --- Texts ---
Rule
Add "LICENSE TEXTS ($($texts.Count) distinct)"
Rule
foreach ($text in $texts.Keys) {
    Add
    Add ('-' * 78)
    Add "Used by: $($texts[$text] -join ', ')"
    Add ('-' * 78)
    Add $text
}

$dirOut = Split-Path $OutFile
if ($dirOut) { New-Item -ItemType Directory -Force $dirOut | Out-Null }
[System.IO.File]::WriteAllText($OutFile, ($sb.ToString() -replace "`r?`n", "`r`n"), [System.Text.UTF8Encoding]::new($false))
Write-Host "Wrote ${OutFile}:$($crates.Count) crates, $($js.Count) JS packages, $($texts.Count) distinct license texts, $($noFile.Count) without a file"
