# Installed-app smoke on testnet, Windows (GitHub runner only). Starts the installed
# dashpay-desktop.exe and drives it through UI Automation, which WebView2 exposes for the page: the
# release build opens no DevTools port, so WebDriver cannot attach to it. Steps: first launch,
# create a wallet (passphrase, recovery phrase, verify) to Home, Add wallet > restore the throwaway
# phrase of testnet-restore.json to Home, Exit, relaunch and unlock, then Settings > About (the
# version is the tag's) and Tools > Information (a candidate's pre-release warning). Every wait checks
# that the app is still running, and Home is held 30 s after create and after restore: an app that
# exits on its own fails the step.
#
#   powershell -File ci/rc-smoke/windows-flow.ps1 -Exe <installed exe> -Out <dir> [-Theme dark] [-Tag vX.Y.Z-rc.N -Sha <commit>]
#
# Writes Out\NN-<step>.png, Out\app-<launch>.log (DW_LOG=info), Out\steps.tsv, Out\summary.md, and a
# UIA dump of the window on a failure. While a recovery-phrase screen is open the app hides its
# window from capture, so a screenshot there shows the desktop.
param(
    [Parameter(Mandatory)] [string] $Exe,
    [Parameter(Mandatory)] [string] $Out,
    [int] $HoldSeconds = 30,
    [ValidateSet('light', 'dark')] [string] $Theme = 'light',
    [string] $Tag = '',
    [string] $Sha = '',
    [switch] $StartOnly
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms, System.Drawing
Add-Type -Namespace RcSmoke -Name Native -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(System.IntPtr h);
[DllImport("user32.dll")] public static extern bool ShowWindow(System.IntPtr h, int cmd);
[DllImport("user32.dll")] public static extern bool SetWindowPos(System.IntPtr h, System.IntPtr after, int x, int y, int cx, int cy, uint flags);
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, System.UIntPtr extra);
[DllImport("user32.dll")] public static extern System.IntPtr GetMenu(System.IntPtr h);
[DllImport("user32.dll")] public static extern int GetMenuItemCount(System.IntPtr m);
[DllImport("user32.dll")] public static extern System.IntPtr GetSubMenu(System.IntPtr m, int pos);
[DllImport("user32.dll")] public static extern uint GetMenuItemID(System.IntPtr m, int pos);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetMenuString(System.IntPtr m, uint item, System.Text.StringBuilder s, int max, uint flags);
[DllImport("user32.dll")] public static extern bool PostMessage(System.IntPtr h, uint msg, System.UIntPtr w, System.IntPtr l);
'@
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$fixture = Get-Content -Raw (Join-Path $PSScriptRoot 'testnet-restore.json') | ConvertFrom-Json
$pass = "rc smoke $($env:GITHUB_RUN_ID) pass"
$data = Join-Path $env:RUNNER_TEMP 'dw-smoke-data'
if (Test-Path $data) { Remove-Item -Recurse -Force $data }
New-Item -ItemType Directory -Force -Path $data | Out-Null
$env:DW_LOG = 'info'
# Recovery phrase words (the fixture's and the created wallet's) never reach a log, a message or a dump.
$script:secrets = [System.Collections.Generic.List[string]]::new()
foreach ($w in ($fixture.phrase -split '\s+')) { if ($w) { $script:secrets.Add($w) } }
function Scrub([string] $text) {
    foreach ($w in $script:secrets) { $text = [regex]::Replace($text, "\b$([regex]::Escape($w))\b", '<word>') }
    return $text
}

$TS = [System.Windows.Automation.TreeScope]
$AE = [System.Windows.Automation.AutomationElement]
$script:proc = $null
$script:launches = 0
$script:hwnd = [IntPtr]::Zero
$script:root = $null

function Alive {
    if ($null -eq $script:proc) { return }
    $script:proc.Refresh()
    if ($script:proc.HasExited) { throw "the app (pid $($script:proc.Id)) exited on its own with code $($script:proc.ExitCode)" }
}
function Launch {
    $script:launches++
    $log = Join-Path $Out "app-$($script:launches).log"
    $script:proc = Start-Process -FilePath $Exe -PassThru -RedirectStandardOutput (Join-Path $Out "app-$($script:launches).out.log") -RedirectStandardError $log `
        -ArgumentList @("--datadir=$data", '--network=testnet', '--window-size=960x620', "--theme=$Theme")
    # Holds the process handle: without it Windows PowerShell's object cannot read the exit code.
    $null = $script:proc.Handle
    Write-Host "launch $($script:launches): $Exe (pid $($script:proc.Id))"
    # The app's own top-level window, not Process.MainWindowHandle, which can pick a small helper window.
    $byPid = New-Object System.Windows.Automation.PropertyCondition($AE::ProcessIdProperty, $script:proc.Id)
    $w = Poll 180 {
        $m = @($AE::RootElement.FindAll($TS::Children, $byPid) | Where-Object { $_.Current.Name -like 'DashPay Desktop*' -and $_.Current.BoundingRectangle.Width -gt 400 })
        if ($m.Count) { $m[0] } else { $null }
    }
    if ($null -eq $w) { throw 'no window after 180 s' }
    $script:root = $w
    $script:hwnd = [IntPtr]$w.Current.NativeWindowHandle
    Front
    return "window '$($w.Current.Name)', pid $($script:proc.Id)"
}
function Front {
    [void][RcSmoke.Native]::ShowWindow($script:hwnd, 9)
    [void][RcSmoke.Native]::SetWindowPos($script:hwnd, [IntPtr](-1), 0, 0, 0, 0, 0x43)
    [void][RcSmoke.Native]::SetForegroundWindow($script:hwnd)
}
function Elements {
    $script:root.FindAll($TS::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
}
function Texts($e) {
    $c = $e.Current
    $t = @($c.Name, $c.HelpText)
    try { $t += $e.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value } catch {}
    $t | Where-Object { $_ }
}
function Hit($e, [string] $re) {
    foreach ($t in (Texts $e)) { if ([regex]::IsMatch($t, $re)) { return $true } }
    return $false
}
# Calls $probe until it returns a value; checks the app is still running on every round.
function Poll([int] $seconds, [scriptblock] $probe) {
    $until = (Get-Date).AddSeconds($seconds)
    do {
        Alive
        $v = $null
        try { $v = & $probe } catch [System.Windows.Automation.ElementNotAvailableException] {}
        if ($null -ne $v) { return $v }
        Start-Sleep -Milliseconds 400
    } while ((Get-Date) -lt $until)
    Alive
    return $null
}
function WaitFor([string] $re, [int] $seconds = 60) {
    $e = Poll $seconds { foreach ($x in (Elements)) { if (Hit $x $re) { return $x } }; $null }
    if ($null -eq $e) { throw (Scrub "timed out waiting for /$re/") }
    return $e
}
function Present([string] $re) {
    foreach ($x in (Elements)) { if (Hit $x $re) { return $true } }
    return $false
}
# Keeps checking for $seconds that the app runs and still shows /$re/.
function Hold([string] $re, [int] $seconds) {
    for ($i = 0; $i -lt $seconds; $i++) { Start-Sleep -Seconds 1; Alive }
    [void](WaitFor $re 10)
}
$pressable = @('ControlType.Button', 'ControlType.CheckBox', 'ControlType.RadioButton', 'ControlType.Hyperlink', 'ControlType.TabItem', 'ControlType.MenuItem', 'ControlType.ListItem')
function Click($e) {
    Front
    $r = $e.Current.BoundingRectangle
    $x = [int]($r.X + $r.Width / 2); $y = [int]($r.Y + $r.Height / 2)
    [void][RcSmoke.Native]::SetCursorPos($x, $y)
    [RcSmoke.Native]::mouse_event(0x2, 0, 0, 0, [UIntPtr]::Zero)
    [RcSmoke.Native]::mouse_event(0x4, 0, 0, 0, [UIntPtr]::Zero)
}
function Press([string] $re, [int] $seconds = 60, [string] $type = '') {
    $e = Poll $seconds {
        $all = @(Elements | Where-Object { $_.Current.IsEnabled -and (Hit $_ $re) })
        $ranked = @($all | Where-Object { if ($type) { $_.Current.ControlType.ProgrammaticName -eq $type } else { $pressable -contains $_.Current.ControlType.ProgrammaticName } })
        if (-not $type) { $ranked += @($all | Where-Object { $pressable -notcontains $_.Current.ControlType.ProgrammaticName }) }
        if ($ranked.Count -gt 0) { $ranked[0] } else { $null }
    }
    if ($null -eq $e) { throw (Scrub "nothing enabled matches /$re/") }
    $kind = $e.Current.ControlType.ProgrammaticName
    $o = $null
    if ($kind -eq 'ControlType.CheckBox' -and $e.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$o)) { $o.Toggle() }
    elseif ($kind -eq 'ControlType.RadioButton') {
        Front
        $e.SetFocus()
        [System.Windows.Forms.SendKeys]::SendWait(' ')
    }
    elseif ($kind -ne 'ControlType.TabItem' -and $e.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$o)) { $o.Invoke() }
    else { Click $e }
    Write-Host (Scrub "pressed $kind '$($e.Current.Name)'")
}
function Fields([string] $kind) {
    @(Elements | Where-Object {
        $c = $_.Current
        @('ControlType.Edit', 'ControlType.ComboBox', 'ControlType.Spinner') -contains $c.ControlType.ProgrammaticName -and
            (($kind -eq 'secure') -eq $c.IsPassword)
    })
}
function Field([string] $spec) {
    $kind, $arg = $spec -split ':', 2
    $f = Poll 60 {
        $all = Fields $kind
        if ($arg -match '^\d+$') { if ($all.Count -gt [int]$arg) { $all[[int]$arg] } else { $null } }
        else { $m = @($all | Where-Object { Hit $_ $arg }); if ($m.Count -gt 0) { $m[0] } else { $null } }
    }
    if ($null -eq $f) { throw "no field $spec" }
    return $f
}
function Value($f) {
    try { return $f.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value } catch { return $null }
}
# Types as a user does (keys into the focused field); a secure field cannot be read back.
function SetText([string] $spec, [string] $text) {
    $f = Field $spec
    $escaped = [regex]::Replace($text, '[+^%~(){}\[\]]', '{$0}')
    for ($i = 0; $i -lt 3; $i++) {
        Front
        $f.SetFocus()
        Start-Sleep -Milliseconds 200
        [System.Windows.Forms.SendKeys]::SendWait('^a{BACKSPACE}')
        [System.Windows.Forms.SendKeys]::SendWait($escaped)
        Start-Sleep -Milliseconds 400
        if ($f.Current.IsPassword) { break }
        $v = Value $f
        if ($null -ne $v -and $v.Length -eq $text.Length) { break }
    }
    $v = Value $f
    if (-not $f.Current.IsPassword -and ($null -eq $v -or $v.Length -ne $text.Length)) { throw "$spec holds $($v.Length) characters, not $($text.Length)" }
    Write-Host "typed into $spec"
}
function TextsMatching([string] $re) {
    @(Elements | Where-Object { @('ControlType.Text', 'ControlType.ListItem') -contains $_.Current.ControlType.ProgrammaticName -and [regex]::IsMatch($_.Current.Name, $re) } | ForEach-Object { $_.Current.Name })
}
function Dump([string] $file) {
    $lines = foreach ($x in (Elements)) {
        $c = $x.Current
        $t = ((Texts $x) -join ' | ') -replace '\s+', ' '
        # Lowercase single words could be a recovery phrase: never written to a dump.
        if ($t -cmatch '^[a-z]{3,8}$') { $t = '<word>' }
        Scrub "$($c.ControlType.ProgrammaticName)$(if (-not $c.IsEnabled) { ' [disabled]' }) $t"
    }
    $lines | Set-Content -Path $file -Encoding utf8
}
$script:n = 0
function Shot([string] $name) {
    $script:n++
    $file = Join-Path $Out ('{0:d2}-{1}.png' -f $script:n, $name)
    try {
        Front
        Start-Sleep -Milliseconds 500
        $r = $script:root.Current.BoundingRectangle
        $bmp = New-Object System.Drawing.Bitmap ([int]$r.Width), ([int]$r.Height)
        [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen([int]$r.X, [int]$r.Y, 0, 0, $bmp.Size)
        $bmp.Save($file, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
    } catch {
        # The window is gone (the app exited): capture the screen instead.
        try {
            $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
            $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
            [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
            $bmp.Save($file, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
        } catch { Write-Host "screenshot ${name}: $_" }
    }
    return (Split-Path -Leaf $file)
}
"" | Set-Content (Join-Path $Out 'steps.tsv')
function Summary {
    $rows = Get-Content (Join-Path $Out 'steps.tsv') | Where-Object { $_ } | ForEach-Object { $c = $_ -split "`t"; "| $($c[0]) | $($c[1]) | $($c[2]) | $($c[3] -replace '\|', '/') | $($c[4]) |" }
    @('| step | result | s | detail | screenshot |', '|---|---|---|---|---|') + $rows | Set-Content (Join-Path $Out 'summary.md') -Encoding utf8
    Get-Content (Join-Path $Out 'summary.md')
}
# Runs one step; the first failure ends the flow (each step needs the one before).
function Step([string] $name, [scriptblock] $body) {
    $t0 = Get-Date
    try {
        $detail = (& $body | Select-Object -Last 1)
        Alive
        $s = Shot $name
        "$name`tPASS`t$([int]((Get-Date) - $t0).TotalSeconds)`t$detail`t$s" | Add-Content (Join-Path $Out 'steps.tsv')
        Write-Host "PASS ${name}: $detail"
    } catch {
        $msg = (Scrub "$($_.Exception.Message)") -replace '\s+', ' '
        $s = Shot "$name-failed"
        try { Dump (Join-Path $Out "uia-$name.txt") } catch {}
        "$name`tFAIL`t$([int]((Get-Date) - $t0).TotalSeconds)`t$msg`t$s" | Add-Content (Join-Path $Out 'steps.tsv')
        Write-Host "::error::${name}: $msg"
        if ($null -ne $script:proc -and -not $script:proc.HasExited) { Stop-Process -Id $script:proc.Id -Force -ErrorAction SilentlyContinue }
        Start-Sleep -Seconds 2
        Get-Content (Join-Path $Out "app-$($script:launches).log") -Tail 60 -ErrorAction SilentlyContinue
        Summary
        exit 1
    }
}
function Unlock {
    if (Present '^DashPay Desktop is an early release$') { Press '^I understand$' 30 }
    [void](WaitFor '^Unlock wallet$' 120)
    SetText 'secure:0' $pass
    Press '^Unlock$' 30 'ControlType.Button'
}

Step 'first-launch' {
    $w = Launch
    [void](WaitFor '^(DashPay Desktop is an early release|Welcome to DashPay Desktop)$' 120)
    "$w; first screen up"
}
# After the first screen: the end of a test that asks only whether the signed app starts.
if ($StartOnly) {
    $script:proc.Refresh()
    Stop-Process -Id $script:proc.Id -Force -ErrorAction SilentlyContinue
    Summary
    exit 0
}
Step 'welcome' {
    if (Present '^DashPay Desktop is an early release$') { Press '^I understand$' 30 }
    [void](WaitFor '^Create a new wallet$' 60)
    'Welcome'
}
Step 'create-wallet' {
    Press '^Create a new wallet$' 30
    [void](WaitFor '^Choose a passphrase$' 60)
    # A lost key goes unnoticed in a password field, so the app's own refusal is what tells: then both are typed again.
    for ($again = 0; ; $again++) {
        SetText 'secure:0' $pass
        SetText 'secure:1' $pass
        Press '^Continue$' 30 'ControlType.Button'
        $next = Poll 90 {
            if (Present '^Your recovery phrase$') { 'phrase' }
            # The second is what it says when the first field stayed empty.
            elseif (Present '^(The supplied passphrases do not match|Enter a passphrase)\.$') { 'refused' }
        }
        if ($next -eq 'phrase') { break }
        if ($next -ne 'refused') { throw 'timed out waiting for /^Your recovery phrase$/' }
        if ($again -eq 2) { throw 'the app refused the passphrases as not matching or empty, 3 times' }
        Write-Host 'the app refused the passphrases as not matching or empty: typing both again'
    }
    Start-Sleep -Seconds 1
    $words = @(TextsMatching '^[a-z]{3,8}$')
    foreach ($w in $words) { $script:secrets.Add($w) }
    if ($words.Count -ne 12) { throw "read $($words.Count) phrase words, not 12" }
    Press '^I have saved my recovery phrase somewhere safe$' 30
    Press '^Continue$' 30 'ControlType.Button'
    [void](WaitFor '^Verify your recovery phrase$' 60)
    Start-Sleep -Seconds 1
    $slots = @(TextsMatching '^Word [0-9]+$')
    if ($slots.Count -lt 1) { throw 'no verify slots' }
    foreach ($s in $slots) {
        $i = [int]($s -replace '\D', '') - 1
        Press "^$($words[$i])$" 20 'ControlType.Button'
        Start-Sleep -Milliseconds 500
    }
    [void](WaitFor '^Your wallet is ready$' 120)
    "12-word phrase, $($slots.Count) words verified, wallet created; passphrases typed again $again times"
}
Step 'created-home' {
    Press '^Open wallet$' 30
    [void](WaitFor '^Receive$' 60)
    Hold '^Receive$' $HoldSeconds
    "Home of the created wallet, app alive for ${HoldSeconds} s"
}
Step 'restore-wallet' {
    Press '^Settings$' 30
    Press '^Wallets$' 30
    Press '^Add wallet' 30
    Press '^Restore from recovery phrase$' 30
    Start-Sleep -Seconds 2
    if (Present '^Unlock wallet$') { SetText 'secure:0' $pass; Press '^Unlock$' 30 'ControlType.Button' }
    [void](WaitFor '^Restore a wallet$' 60)
    SetText 'edit:0' $fixture.phrase
    Press '^Advanced options(:| \(|$)' 60
    Press '^A block height$' 30 'ControlType.RadioButton'
    SetText 'edit:Block height' ([string]$fixture.scanHeight)
    Press '^Restore wallet$' 30 'ControlType.Button'
    [void](WaitFor '^Your wallet is ready$' 180)
    "restored from height $($fixture.scanHeight)"
}
Step 'restored-home' {
    Press '^Open wallet$' 30
    [void](WaitFor '^Receive$' 60)
    Hold '^Receive$' $HoldSeconds
    "Home of the restored wallet, app alive for ${HoldSeconds} s"
}
# The window's native menu items (the menu bar is in the raw view, beside the web content).
function MenuItems($parent, [int] $depth) {
    $walker = [System.Windows.Automation.TreeWalker]::RawViewWalker
    $c = $walker.GetFirstChild($parent)
    while ($null -ne $c) {
        $kind = $c.Current.ControlType.ProgrammaticName
        if ($kind -eq 'ControlType.MenuItem') { $c }
        if ($depth -gt 0 -and ($kind -eq 'ControlType.MenuBar' -or $kind -eq 'ControlType.Menu' -or $kind -eq 'ControlType.TitleBar')) { MenuItems $c ($depth - 1) }
        $c = $walker.GetNextSibling($c)
    }
}
# The window's Win32 menu bar, which UI Automation may not show: posts the item's WM_COMMAND, as
# choosing it does. Returns the menu path chosen.
function MenuCommand([string] $menuRe, [string] $itemRe) {
    $name = { param($m, $i) $sb = New-Object System.Text.StringBuilder 256; [void][RcSmoke.Native]::GetMenuString($m, [uint32]$i, $sb, 256, 0x400); ($sb.ToString() -split "`t")[0] -replace '&', '' }
    $bar = [RcSmoke.Native]::GetMenu($script:hwnd)
    if ($bar -eq [IntPtr]::Zero) { throw 'the window has no menu bar' }
    $n = [RcSmoke.Native]::GetMenuItemCount($bar)
    if ($n -le 0) { throw 'the menu bar is empty' }
    $tops = @(0..($n - 1) | ForEach-Object { & $name $bar $_ })
    $t = [array]::FindIndex([string[]]$tops, [Predicate[string]] { param($x) $x -match $menuRe })
    if ($t -lt 0) { throw "no menu /$menuRe/ in the menu bar: $($tops -join ', ')" }
    $sub = [RcSmoke.Native]::GetSubMenu($bar, $t)
    $n = [RcSmoke.Native]::GetMenuItemCount($sub)
    if ($n -le 0) { throw "the menu $($tops[$t]) is empty" }
    $items = @(0..($n - 1) | ForEach-Object { & $name $sub $_ })
    $i = [array]::FindIndex([string[]]$items, [Predicate[string]] { param($x) $x -match $itemRe })
    if ($i -lt 0) { throw "no item /$itemRe/ in $($tops[$t]): $($items -join ', ')" }
    $id = [RcSmoke.Native]::GetMenuItemID($sub, $i)
    if (-not [RcSmoke.Native]::PostMessage($script:hwnd, 0x111, [UIntPtr]$id, [IntPtr]::Zero)) { throw "could not post the menu command $id" }
    "$($tops[$t]) > $($items[$i])"
}
# A native menu's item (File > Exit, Tools > Information): through UI Automation, where its popup
# (class #32768) is a top-level window of its own, else through the Win32 menu.
function MenuPick([string] $menuRe, [string] $itemRe) {
    $items = @(MenuItems $script:root 2)
    Write-Host "menu items: $(($items | ForEach-Object { $_.Current.Name }) -join ', ')"
    $menu = @($items | Where-Object { $_.Current.Name -match $menuRe })
    if (-not $menu.Count) { Write-Host "chose $(MenuCommand $menuRe $itemRe) (Win32 menu)"; return }
    Front
    $o = $null
    if ($menu[0].TryGetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern, [ref]$o)) { $o.Expand() } else { Click $menu[0] }
    $popup = New-Object System.Windows.Automation.PropertyCondition($AE::ClassNameProperty, '#32768')
    $item = Poll 10 {
        $m = @($AE::RootElement.FindAll($TS::Children, $popup) | ForEach-Object { MenuItems $_ 2 } | Where-Object { $_.Current.Name -match $itemRe })
        if ($m.Count) { $m[0] } else { $null }
    }
    if ($null -eq $item) { throw "no item /$itemRe/ in the menu /$menuRe/" }
    if ($item.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$o)) { $o.Invoke() } else { Click $item }
}
function MenuExit { MenuPick '^&?File$' '^&?Exit' }
# Waits for /$re/ and scrolls it into view; returns its text.
function Show([string] $re, [int] $seconds = 30) {
    $e = WaitFor $re $seconds
    $o = $null
    if ($e.TryGetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern, [ref]$o)) { try { $o.ScrollIntoView() } catch {} }
    Start-Sleep -Milliseconds 400
    return (@(Texts $e | Where-Object { [regex]::IsMatch($_, $re) }) + @(Texts $e))[0]
}
# Ends the app as a user does: File > Exit, else its shortcut Ctrl+Q, else the window's close
# button (the app has no other window, so closing it quits). The app ends with exit code 0.
Step 'exit' {
    $p = $script:proc
    $how = 'File > Exit'
    try { MenuExit } catch {
        Write-Host "menu: $($_.Exception.Message); pressing Ctrl+Q"
        $how = 'Ctrl+Q'
        Front
        [System.Windows.Forms.SendKeys]::SendWait('^q')
    }
    if (-not $p.WaitForExit(30000)) {
        Write-Host "still running 30 s after $how; closing the window"
        $how = 'closing the window'
        $o = $null
        try {
            if ($script:root.TryGetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern, [ref]$o)) { $o.Close() }
            else { Front; [System.Windows.Forms.SendKeys]::SendWait('%{F4}') }
        } catch { Write-Host "close: $($_.Exception.Message)" }
    }
    if (-not $p.WaitForExit(60000)) { throw "the app still runs 60 s after $how" }
    $script:proc = $null
    if ($p.ExitCode -ne 0) { throw "the app exited with code $($p.ExitCode) after $how" }
    Start-Sleep -Seconds 5
    "$how; exited with code 0"
}
Step 'relaunch-unlock' {
    $w = Launch
    Unlock
    [void](WaitFor '^Receive$' 120)
    Hold '^Receive$' 10
    "$w; unlocked to Home"
}

Step 'about' {
    Press '^Settings$' 30
    Press '^About$' 30
    $want = $Tag -replace '^v', ''
    if (-not $want) { $want = (Get-Item $Exe).VersionInfo.ProductVersion }
    $v = Show "^v?$([regex]::Escape($want))( \(| \u00B7 |\+)[0-9a-f]{7,}" 30
    $commit = [regex]::Match($v, '[0-9a-f]{7,40}').Value
    if ($commit -and $Sha -and -not $Sha.StartsWith($commit)) { throw "About names commit $commit, not $($Sha.Substring(0, 9))" }
    [void](WaitFor '^Version$' 10)
    "Settings > About: Version $v"
}
# The banner shows only the most severe warning, so a more severe one is waited out.
Step 'information' {
    try { MenuPick '^&?Tools$' '^&?Information' } catch {
        Write-Host "menu: $($_.Exception.Message); pressing Ctrl+Shift+I"
        Front
        [System.Windows.Forms.SendKeys]::SendWait('^+i')
    }
    [void](WaitFor '^Client version$' 60)
    $warn = '^This is a pre-release test build - use at your own risk - do not use for mining or merchant applications$'
    $other = "^(The wallet was not shut down cleanly|Sync has not made progress|Check your computer.s date|Dash Platform data cannot be verified)"
    if (Present $other) { Write-Host "a more severe warning shows first: $((TextsMatching $other) -join '; ')" }
    if ($Tag -match '-') {
        try { $w = Show $warn 120 } catch {
            if ($_.Exception.Message -like 'the app*exited*') { throw }
            throw "no pre-release warning after 120 s; banner: $((TextsMatching $other) -join '; ')"
        }
        "Tools > Information warns: $w"
    } else {
        $clear = Poll 120 { if (Present $other) { $null } else { $true } }
        if ($null -eq $clear) { throw 'a more severe warning still shows after 120 s' }
        Start-Sleep -Seconds 3
        if (Present $warn) { throw 'a final release shows the pre-release warning' }
        'Tools > Information: no pre-release warning on a final release'
    }
}

$script:proc.Refresh()
Stop-Process -Id $script:proc.Id -Force -ErrorAction SilentlyContinue
Summary
