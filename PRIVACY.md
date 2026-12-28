# Privacy Policy

Version 2026-12-28.4

**In short:** your voice is processed on your PC. Cast does not upload it, and does not save recordings of it. The people who
make Cast ("we") receive no data from the app: there is no account, no advertising, no tracking and no
usage statistics.

## Your voice

Cast processes your microphone in your PC's memory while it is on, and passes the result to the audio
device you chose. It does not save the sound.

On the Scan screen, Cast records about half a minute for the Mic Scan. If you click "Record yourself", it
also records up to 10 seconds so you can hear yourself in different styles. Both recordings are kept in
memory only, never written to disk, and deleted when you leave the Scan screen or close Cast. The settings
from the scan are saved when you save a style.

The separate command-line tool `cast.exe` can save sound to a file, but only when you run a command that
asks for it.

Apps you connect to Cast, such as Discord or OBS, receive the cleaned sound just as they would from any
microphone. Their own privacy policies apply to what they do with it.

## What is saved on your PC

These stay on your PC and are not sent to us:

- `%APPDATA%\Cast`: your settings, styles, hotkeys, microphone and output names, the ID Windows gives your
  microphone, the settings from your last scan, per-app rules, whether Cast was on, and which version of
  the terms you agreed to.
- `%LOCALAPPDATA%\app.cast.mic`: files that Microsoft WebView2 needs to show Cast's window, a copy of your
  settings, and the names of apps you gave a style.
- Your temporary folder: the VB-CABLE package, only while its setup is open, and the setup of an update until
  Cast next starts.
- If you turn on "start with Windows", one startup entry in the Windows registry.

If you give apps their own style, Cast looks at which apps are using a microphone in order to pick the
style. While you add an app, it also lists the programs you have open. It keeps the rules
you set and the names of the apps you added, not a history of what you use.

**To delete everything:** uninstall Cast, then delete the first two folders if they are still there.

## When Cast goes online

Cast itself goes online only in these cases:

- **Checking for updates.** After you agree to the terms, Cast asks GitHub for the newest version number each
  time its window opens, so that you hear about fixes. It sends no name, ID or details about your PC. You can
  turn this off in Settings; "Check for updates" there still asks once each time you click it.
- **Update now.** If you click it, Cast downloads the new setup from GitHub, checks that it was signed by
  us, and opens it. Cast never installs an update by itself.
- **Install VB-CABLE.** Cast downloads the package from VB-Audio's site when you press the button.

As with any connection, GitHub or VB-Audio can see your IP address. Where the law asks for a reason, ours for
the update check is our and your interest in keeping Cast safe and working. Their privacy policies apply:
[GitHub](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement),
[VB-Audio](https://vb-audio.com).

The setup program may also download Microsoft WebView2 from Microsoft if your PC doesn't have it.

## Microsoft WebView2 and Windows

Cast's window is drawn by Microsoft Edge WebView2, a part of Windows. Cast blocks its own pages in that
window from reaching the internet, and turns off WebView2's SmartScreen checks and background updates.

WebView2 itself still connects to Microsoft when Cast's window opens. Microsoft says it always collects
some required diagnostic data, and that an app cannot turn all of it off. Windows may also send crash
reports. That information goes to Microsoft, not to us, and is
covered by the [Microsoft Privacy Statement](https://privacy.microsoft.com/privacystatement). You can
limit the optional part in Windows Settings > Privacy & security > Diagnostics & feedback.

## Your rights

Laws such as the GDPR give you rights to see, correct or delete data a company holds about you. Because
the app sends us nothing, we hold nothing from it. Everything Cast saves is in the folders above, under your
control.

If you open an issue on GitHub, what you write there is public and handled by GitHub.

## Changes and contact

If this policy changes in a way that matters, a new version of Cast will show it and ask you to agree
again. Questions: https://github.com/Epochiya/Cast/issues. Don't put private information in an issue.
