# Changelog

## 0.1.2

- An AI now does the listening in **Scan**. One finds your voice among typing, fans and other sounds. Another, trained on
  people's ratings of recordings, compares eight versions of your own voice and keeps the settings it rates best. It all
  happens on your PC.
- The styles you can try after a scan now sound clearly different from each other.
- Your voice sounds more natural in a noisy room: quiet word endings are no longer cut off, typing is removed much
  better, and there is 20 ms less delay. Cast switches to the new **Best** noise engine by itself.
- When your PC is very busy, Cast keeps its place ahead of games, and if it still has to use its simplest noise removal
  it goes back to the good one by itself. Before, it stayed on the simple one, and so did the message about it.
- Fixed: muting with the button in Cast could freeze it, so you couldn't unmute, turn it off or open it again.
- Playing your recording and **Hear yourself** now use whatever Windows plays through: speakers, headphones,
  Bluetooth, anything. VB-CABLE is only for your mic.
- Every mic and output works as it is set up. You no longer have to change anything to 48000 Hz.

## 0.1.1

- Cast checks GitHub for a new version when it opens and tells you. You can turn that off in Settings.
- **Update now** downloads, checks and installs a new version in one click. Every update is signed, and Cast
  refuses one that isn't.
- **Check for updates** button in Settings.
- After an update, Cast tells you what's new.
- The Terms of Use and Privacy Policy say how updates work, so Cast asks you to agree again.

## 0.1.0

The first public version.

- Live AI noise removal with four engines, and a slider for how much to remove.
- A full voice chain: rumble, hum, gate, pops, sharp S, tone, leveller, breaths, auto volume and limiter.
- Mic Scan: half a minute of listening, a grade for your mic and room, and styles made to fit.
- Your apps: a style per app, switched by itself.
- Tray icon, global hotkeys, push to talk, and start with Windows.
- Helps you install VB-CABLE from VB-Audio's own site.
- `cast.exe` for the command line.

Known limits: Windows 10/11 x64 only, not code-signed yet (Windows warns when you open the installer), and
other apps hear Cast through VB-CABLE.
