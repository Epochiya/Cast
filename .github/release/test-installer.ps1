# Installs, upgrades and uninstalls Cast on the CI runner the way a new user would, and fails if
# anything is off. It clicks through the real setup windows and saves screenshots to -OutDir.
# It changes the machine it runs on (including removing WebView2): never run it on your own PC.
param(
    [Parameter(Mandatory)][string]$Setup,     # the installer to release
    [Parameter(Mandatory)][string]$OldSetup,  # the same app bundled as an older version
    [Parameter(Mandatory)][string]$OutDir
)
$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'Only for a throwaway CI runner.' }
$Setup = (Resolve-Path $Setup).Path
$OldSetup = (Resolve-Path $OldSetup).Path
$OutDir = (New-Item -ItemType Directory -Force $OutDir).FullName

Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type @'
using System; using System.Collections.Generic; using System.Runtime.InteropServices; using System.Text;
public static class Win {
    delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32")] static extern bool EnumWindows(EnumProc p, IntPtr l);
    [DllImport("user32")] static extern bool EnumChildWindows(IntPtr h, EnumProc p, IntPtr l);
    [DllImport("user32")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32", CharSet = CharSet.Unicode)] static extern IntPtr SendMessageTimeout(IntPtr h, uint m, IntPtr w, StringBuilder l, uint f, uint t, out IntPtr r);
    [DllImport("user32")] static extern IntPtr SendMessageTimeout(IntPtr h, uint m, IntPtr w, IntPtr l, uint f, uint t, out IntPtr r);
    [DllImport("user32")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32")] public static extern bool IsWindowEnabled(IntPtr h);
    [DllImport("user32")] public static extern IntPtr GetDlgItem(IntPtr h, int id);
    [DllImport("user32")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
    public static string Text(IntPtr h) { var s = new StringBuilder(4096); IntPtr r; SendMessageTimeout(h, 0x000D, (IntPtr)4096, s, 2, 2000, out r); return s.ToString(); }
    public static string Class(IntPtr h) { var s = new StringBuilder(256); GetClassName(h, s, 256); return s.ToString(); }
    public static bool Checked(IntPtr h) { IntPtr r; SendMessageTimeout(h, 0x00F0, IntPtr.Zero, IntPtr.Zero, 2, 2000, out r); return r == (IntPtr)1; }
    public struct RECT { public int L, T, R, B; }
    [DllImport("user32")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32")] static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32")] static extern bool SetCursorPos(int x, int y);
    [DllImport("user32")] static extern void mouse_event(uint f, uint x, uint y, uint d, IntPtr e);
    [DllImport("user32")] static extern int GetDlgCtrlID(IntPtr h);
    [DllImport("user32")] static extern IntPtr GetParent(IntPtr h);
    // What Windows sends a dialog when its button is clicked.
    public static void Click(IntPtr h) { PostMessage(GetParent(h), 0x0111, (IntPtr)GetDlgCtrlID(h), h); }
    public static void Tick(IntPtr h) { PostMessage(h, 0x00F5, IntPtr.Zero, IntPtr.Zero); }
    public static void MouseClick(IntPtr top, IntPtr h) { RECT r; SetForegroundWindow(top); GetWindowRect(h, out r); SetCursorPos((r.L + r.R) / 2, (r.T + r.B) / 2); mouse_event(2, 0, 0, 0, IntPtr.Zero); mouse_event(4, 0, 0, 0, IntPtr.Zero); }
    public static IntPtr[] Top(uint[] pids) { var l = new List<IntPtr>(); EnumWindows((h, x) => { uint p; GetWindowThreadProcessId(h, out p); if (Array.IndexOf(pids, p) >= 0 && IsWindowVisible(h)) l.Add(h); return true; }, IntPtr.Zero); return l.ToArray(); }
    public static IntPtr[] Children(IntPtr w) { var l = new List<IntPtr>(); EnumChildWindows(w, (h, x) => { if (IsWindowVisible(h)) l.Add(h); return true; }, IntPtr.Zero); return l.ToArray(); }
}
'@

$dir = "$env:LOCALAPPDATA\Cast"
$data = "$env:APPDATA\Cast"
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$approvedKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run'
$uninstKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Cast'
$menu = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Cast.lnk"
$desktop = Join-Path ([Environment]::GetFolderPath('Desktop')) 'Cast.lnk'
$newVersion = (Get-Content crates/cast-app/tauri.conf.json -Raw | ConvertFrom-Json).version

$script:failed = 0
function Check([string]$what, [bool]$ok, [string]$detail = '') {
    if ($ok) { Write-Host "  PASS  $what" }
    else { $script:failed++; Write-Host "::error::installer test: $what $detail"; Write-Host "  FAIL  $what $detail" }
}
function Step([string]$title) { Write-Host "`n=== $title" }
function RegValue([string]$key, [string]$name) { (Get-ItemProperty $key -Name $name -ErrorAction SilentlyContinue).$name }
function InstalledVersion { RegValue $uninstKey 'DisplayVersion' }
function CastApps { @(Get-Process CastApp -ErrorAction SilentlyContinue) }
function WaitFor([scriptblock]$cond, [int]$seconds) {
    for ($i = 0; $i -lt $seconds * 2; $i++) { if (& $cond) { return $true }; Start-Sleep -Milliseconds 500 }
    return $false
}
$script:shot = 0
function Shot([string]$name) {
    try {
        $b = [System.Windows.Forms.SystemInformation]::VirtualScreen
        $bmp = [System.Drawing.Bitmap]::new($b.Width, $b.Height)
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
        $script:shot++
        $bmp.Save((Join-Path $OutDir ('{0:d2}-{1}.png' -f $script:shot, $name)))
        $g.Dispose(); $bmp.Dispose()
    } catch { Write-Host "  (no screenshot: $($_.Exception.Message))" }
}

# Clicks through a setup or uninstall wizard with its default choices until it exits. Returns what it
# saw: message boxes, and the radio buttons with their state. -UninstallFirst picks the first option.
function Drive([string]$exe, [string]$name, [switch]$UninstallFirst) {
    $seen = [pscustomobject]@{ Boxes = @(); Radios = @(); Finished = $false }
    $p = Start-Process $exe -PassThru
    $deadline = (Get-Date).AddMinutes(4)
    $last = ''
    $same = 0
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 700
        if ($p.HasExited) { $seen.Finished = $true; break }
        $ids = @([uint32]$p.Id) + @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$($p.Id)" |
            Where-Object Name -ne 'CastApp.exe' | ForEach-Object { [uint32]$_.ProcessId })
        $windows = [Win]::Top($ids) | Where-Object { [Win]::Class($_) -eq '#32770' }
        foreach ($w in $windows) {
            $boxText = [Win]::GetDlgItem($w, 0xFFFF)
            $isWizard = [Win]::GetDlgItem($w, 1028) -ne [IntPtr]::Zero  # NSIS's branding text
            if (-not $isWizard) {
                $text = if ($boxText -ne [IntPtr]::Zero) { [Win]::Text($boxText) } else { [Win]::Text($w) }
                $seen.Boxes += $text
                Write-Host "  [box] $(($text -split "`n")[0])"
                Shot "$name-box"
                # OK. A box with only an OK button gives it the id of Cancel.
                $button = [Win]::GetDlgItem($w, 1)
                if ($button -eq [IntPtr]::Zero) { $button = [Win]::GetDlgItem($w, 2) }
                [Win]::Click($button)
                Start-Sleep -Milliseconds 500
                break
            }
            $next = [Win]::GetDlgItem($w, 1)
            if (-not [Win]::IsWindowEnabled($w) -or -not [Win]::IsWindowEnabled($next)) { continue }
            $children = [Win]::Children($w)
            $page = ($children | ForEach-Object { [Win]::Text($_) } | Where-Object { $_ }) -join ' | '
            $radios = @($children | Where-Object { [Win]::Class($_) -eq 'Button' -and [Win]::Text($_) -match 'ninstall' -and $_ -ne $next })
            if ($radios.Count -ge 2 -and -not $seen.Radios) {
                $seen.Radios = @($radios | ForEach-Object { [pscustomobject]@{ Text = [Win]::Text($_); Checked = [Win]::Checked($_) } })
                if ($UninstallFirst) { [Win]::Tick($radios[0]); Start-Sleep -Milliseconds 500 }
            }
            if ($page -ne $last) {
                $last = $page
                $same = 0
                Write-Host "  [page] $($page.Substring(0, [Math]::Min(150, $page.Length)))"
                Shot $name
            }
            # A page that ignores the message gets a real mouse click after a few tries.
            if (++$same -le 8) { [Win]::Click($next) }
            else {
                if ($same -eq 9) { Write-Host "  (page still there; using the mouse. CastApp running: $((CastApps).Count))" }
                [Win]::MouseClick($w, $next)
            }
            if ($same -gt 60) { $deadline = Get-Date }
        }
    }
    if (-not $seen.Finished) { Shot "$name-stuck"; Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
    Check "$name finished" $seen.Finished '(stuck: see the screenshots)'
    return $seen
}
function Silent([string]$exe) {
    $p = Start-Process $exe -ArgumentList '/S' -PassThru -Wait
    return $p.ExitCode
}
# How many different colors a grid of points in Cast's window has: an empty window has one or two.
function Colors {
    $app = CastApps | Where-Object MainWindowHandle -ne 0 | Select-Object -First 1
    if (-not $app) { return 0 }
    $r = [Win+RECT]::new()
    if (-not [Win]::GetWindowRect($app.MainWindowHandle, [ref]$r) -or $r.R -le $r.L) { return 0 }
    $screen = [System.Windows.Forms.SystemInformation]::VirtualScreen
    $x0 = [Math]::Max($r.L, 0) + 8; $y0 = [Math]::Max($r.T, 0) + 40
    $width = [Math]::Min($r.R, $screen.Width) - $x0 - 8; $height = [Math]::Min($r.B, $screen.Height - 48) - $y0 - 8
    $bmp = [System.Drawing.Bitmap]::new($width, $height)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($x0, $y0, 0, 0, $bmp.Size)
    $set = [System.Collections.Generic.HashSet[int]]::new()
    for ($x = 0; $x -lt $width; $x += 5) { for ($y = 0; $y -lt $height; $y += 5) { [void]$set.Add($bmp.GetPixel($x, $y).ToArgb()) } }
    $g.Dispose(); $bmp.Dispose()
    return $set.Count
}
function AppRuns([string]$name) {
    if (-not (CastApps)) { Start-Process "$dir\CastApp.exe" }
    # Not just a window: wait until the screen inside it is drawn (WebView2 needs a few seconds).
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $ok = WaitFor { (Colors) -gt 25 } 60
    Write-Host "  (${name}: $(Colors) colors in the window after $([int]$watch.Elapsed.TotalSeconds) s)"
    Shot $name
    return $ok -and (CastApps).Count -gt 0
}

Step 'The files need nothing a clean Windows lacks'
foreach ($exe in 'out/pkg/CastApp.exe', 'out/pkg/cast.exe') {
    $bytes = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($exe))
    $crt = [regex]::Matches($bytes, '(?i)(vcruntime140(_1)?|msvcp140)\.dll') | ForEach-Object Value | Sort-Object -Unique
    Check "$exe doesn't need the Visual C++ runtime" (-not $crt) "(imports $crt)"
}
$stub = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($Setup)[0..400000])
Check 'the installer asks for no admin rights' ($stub -match 'requestedExecutionLevel level="asInvoker"')

Step 'First install, clicking through (older version)'
$seen = Drive $OldSetup 'install'
Check 'tells a new user that Cast offers VB-CABLE on first start' ([bool]($seen.Boxes -match 'VB-CABLE[\s\S]*Cast offers to install it when you first start it'))
Check 'installs per user' ((Test-Path "$dir\CastApp.exe") -and (Test-Path $uninstKey) -and -not (Test-Path 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Cast'))
Check 'has a Start-menu entry' (Test-Path $menu)
foreach ($f in 'cast.exe', 'uninstall.exe', 'THIRD_PARTY_LICENSES.txt', 'README.md', 'LICENSE', 'TERMS.md', 'PRIVACY.md', 'docs\VBCABLE.md', 'models\DeepFilterNet3_onnx.tar.gz', 'models\hush_16k_onnx.tar.gz', 'models\LICENSE-hush.txt') {
    Check "installs $f" (Test-Path "$dir\$f")
}
$oldVersion = InstalledVersion
Check 'the app starts and shows its window' (AppRuns 'first-run')

Step 'Upgrade over it while Cast is running'
# What a user would have by now. The Run entry is what "start with Windows" writes.
New-Item -ItemType Directory -Force $data | Out-Null
Set-Content "$data\installer-test.json" '{}'
$runValue = "`"$dir\CastApp.exe`" --minimized"
Set-ItemProperty $runKey -Name Cast -Value $runValue
New-Item $approvedKey -Force -ErrorAction SilentlyContinue | Out-Null
Set-ItemProperty $approvedKey -Name Cast -Type Binary -Value ([byte[]](3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0))
Set-Content "$dir\THIRD-PARTY-NOTICES.txt" 'left by an older version'
$seen = Drive $Setup 'upgrade'
Check 'preselects upgrading in place' ($seen.Radios.Count -ge 2 -and $seen.Radios[1].Checked -and -not $seen.Radios[0].Checked) "($($seen.Radios | ConvertTo-Json -Compress))"
Check 'offers to close the running app' ([bool]($seen.Boxes -match 'is running'))
Check "doesn't repeat the VB-CABLE message" (-not ($seen.Boxes -match 'VB-CABLE'))
Check "is now $newVersion, was $oldVersion" ((InstalledVersion) -eq $newVersion -and $oldVersion -ne $newVersion)
Check 'keeps "start with Windows"' ((RegValue $runKey 'Cast') -eq $runValue)
Check 'keeps the Start-menu entry' (Test-Path $menu)
Check 'removes files of older versions' (-not (Test-Path "$dir\THIRD-PARTY-NOTICES.txt"))
Check 'the app starts after the upgrade' (AppRuns 'after-upgrade')

Step '"Update now": the setup as Cast itself opens it, while Cast is running'
Check 'going back to the older version works' ((Silent $OldSetup) -eq 0 -and (InstalledVersion) -eq $oldVersion)
Check '(the app is running)' (AppRuns 'before-update-now')
$before = (CastApps).Id
$p = Start-Process $Setup -ArgumentList '/P', '/R', '/UPDATE' -PassThru
$done = $p.WaitForExit(120000)
if (-not $done) { Shot 'update-now-stuck'; Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
Check 'finishes without a click' $done
Check "is now $newVersion" ((InstalledVersion) -eq $newVersion)
Check 'Cast opens again by itself' (WaitFor { @(CastApps | Where-Object { $_.Id -notin $before }).Count -gt 0 } 30)
Check 'and shows its window' (AppRuns 'after-update-now')
Check 'keeps "start with Windows"' ((RegValue $runKey 'Cast') -eq $runValue)
Check 'keeps the Start-menu entry' (Test-Path $menu)
Check 'keeps presets and profiles' (Test-Path "$data\installer-test.json")

Step 'Upgrade with "Uninstall before installing"'
Check 'going back to the older version works' ((Silent $OldSetup) -eq 0 -and (InstalledVersion) -eq $oldVersion)
$seen = Drive $Setup 'upgrade-uninstall-first' -UninstallFirst
Check "is $newVersion again" ((InstalledVersion) -eq $newVersion -and (Test-Path "$dir\CastApp.exe"))
Check 'keeps "start with Windows"' ((RegValue $runKey 'Cast') -eq $runValue)
Check 'keeps the Start-menu entry' (Test-Path $menu)
Check "doesn't repeat the VB-CABLE message" (-not ($seen.Boxes -match 'VB-CABLE'))
Check 'keeps presets and profiles' (Test-Path "$data\installer-test.json")

Step 'Missing model'
Remove-Item "$dir\models\DeepFilterNet3_onnx.tar.gz"
$doctor = (& "$dir\cast.exe" doctor 2>&1 | Out-String)
$code = $LASTEXITCODE
Write-Host $doctor
Check 'cast doctor names it and says how to fix it' ($code -ne 0 -and $doctor -match 'DeepFilterNet3_onnx.tar.gz missing' -and $doctor -match 'Run the Cast installer again')
Check 'running the installer again restores it' ((Silent $Setup) -eq 0 -and (Test-Path "$dir\models\DeepFilterNet3_onnx.tar.gz"))

Step 'Reinstall while the command line is running'
# Ten minutes of silence keep `cast render` busy long enough.
$wav = Join-Path $env:RUNNER_TEMP 'silence.wav'
$n = 48000 * 2 * 600
$w = [IO.BinaryWriter]::new([IO.File]::Create($wav))
$w.Write([Text.Encoding]::ASCII.GetBytes('RIFF')); $w.Write([int](36 + $n)); $w.Write([Text.Encoding]::ASCII.GetBytes('WAVEfmt '))
$w.Write([int]16); $w.Write([int16]1); $w.Write([int16]1); $w.Write([int]48000); $w.Write([int]96000); $w.Write([int16]2); $w.Write([int16]16)
$w.Write([Text.Encoding]::ASCII.GetBytes('data')); $w.Write([int]$n); $w.Write([byte[]]::new($n)); $w.Close()
$cli = Start-Process "$dir\cast.exe" -ArgumentList 'render', "`"$wav`"", "`"$wav.out.wav`"" -PassThru -WindowStyle Hidden
Start-Sleep -Seconds 2
Check '(cast.exe is busy)' (-not $cli.HasExited)
Remove-Item "$dir\docs\VBCABLE.md"
$code = Silent $Setup
Check 'closes cast.exe and finishes' ($code -eq 0 -and $cli.HasExited -and (Test-Path "$dir\docs\VBCABLE.md")) "(exit code $code)"

Step 'Uninstall while Cast is running'
Check '(the app is running)' (AppRuns 'before-uninstall')
$null = Silent "$dir\uninstall.exe"
$gone = WaitFor { -not (Test-Path $dir) } 60
Check 'removes the program folder' $gone "(left: $((Get-ChildItem $dir -Recurse -ErrorAction SilentlyContinue).FullName -join ', '))"
Check 'closes the app' ((CastApps).Count -eq 0)
Check 'removes "start with Windows"' ($null -eq (RegValue $runKey 'Cast'))
Check "removes Windows' on/off choice for it" ($null -eq (RegValue $approvedKey 'Cast'))
Check 'removes the shortcuts' (-not (Test-Path $menu) -and -not (Test-Path $desktop))
Check 'leaves the installed-apps list' (-not (Test-Path $uninstKey))
Check 'keeps presets and profiles' (Test-Path "$data\installer-test.json")
Remove-Item "$data\installer-test.json" -ErrorAction SilentlyContinue

Step 'As a standard user (no admin rights)'
# A throwaway account on this runner; the password is random and never printed.
$name = 'casttest'
$password = ConvertTo-SecureString "Aa1!$([guid]::NewGuid())" -AsPlainText -Force
New-LocalUser $name -Password $password | Out-Null
Add-LocalGroupMember -SID 'S-1-5-32-545' -Member $name -ErrorAction SilentlyContinue
$public = "$env:PUBLIC\cast-setup.exe"
Copy-Item $Setup $public
$cred = [pscredential]::new($name, $password)
try {
    $p = Start-Process $public -ArgumentList '/S' -Credential $cred -LoadUserProfile -UseNewEnvironment -WorkingDirectory $env:PUBLIC -PassThru
    $done = $p.WaitForExit(180000)
    $theirs = "$env:SystemDrive\Users\$name\AppData\Local\Cast"
    if (-not (Test-Path "$theirs\CastApp.exe")) {
        Write-Host "  profiles: $((Get-ChildItem "$env:SystemDrive\Users").Name -join ', '); Cast in the admin's profile: $(Test-Path "$dir\CastApp.exe")"
    }
    Check 'installs into their own profile' ($done -and $p.ExitCode -eq 0 -and (Test-Path "$theirs\CastApp.exe")) "(exit code $($p.ExitCode))"
} catch { Check 'installs' $false "($($_.Exception.Message))" }

Step 'Without WebView2'
$wv = "${env:ProgramFiles(x86)}\Microsoft\EdgeWebView\Application"
$client = 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
$remover = Get-ChildItem "$wv\*\Installer\setup.exe" -ErrorAction SilentlyContinue | Select-Object -First 1
if ($remover) { Start-Process $remover.FullName -ArgumentList '--uninstall --msedgewebview --system-level --verbose-logging --force-uninstall' -Wait }
$removed = WaitFor { -not (RegValue $client 'pv') } 60
if (-not $removed) {
    Write-Host "::warning::installer test: couldn't remove WebView2 from the runner, so that case is untested"
} else {
    Check '(WebView2 is gone)' (-not (Test-Path "$wv\*\msedgewebview2.exe"))
    $code = Silent $Setup
    $pv = (RegValue $client 'pv'), (RegValue 'HKCU:\SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}' 'pv') | Where-Object { $_ }
    Check 'the installer adds WebView2' ($code -eq 0 -and $pv) "(exit code $code)"
    Check 'the app starts' (AppRuns 'after-webview2')
    CastApps | Stop-Process -Force
    $null = Silent "$dir\uninstall.exe"
}

Write-Host ''
if ($script:failed) { Write-Error "$($script:failed) installer check(s) failed"; exit 1 }
Write-Host 'All installer checks passed.'
exit 0 # not the exit code of the last program above (cast doctor fails on purpose)
