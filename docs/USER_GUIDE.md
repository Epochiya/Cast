# Cast user guide

Cast makes any microphone sound clearer. It removes background noise, evens out your level and tone,
and passes the result to Discord, OBS, Zoom or games as a microphone. Everything runs on your PC: no
account, and Cast sends us no data ([privacy policy](../PRIVACY.md)).

```
your mic -> Cast -> virtual cable "CABLE Output" -> Discord / OBS / Zoom / games
```

## 1. Install

1. **Install Cast.** Download `Cast-<version>-windows-x64-setup.exe` from the Releases page and run it.
   It installs for your Windows user only, so it doesn't ask for an administrator password.
   - Cast isn't code-signed yet, so Windows may show **"Windows protected your PC"**. Click
     **More info**, then **Run anyway**.
2. **Start Cast** from the Start menu. The first time, it asks you to agree to the Terms of Use and Privacy
   Policy. Your mic stays closed until you do.
3. **Install VB-CABLE.** This is the free virtual cable (donationware by VB-Audio) that carries your
   voice to other apps. If you don't have it, Home shows a notice:
   1. Click **Install VB-CABLE**. Cast downloads the package from VB-Audio's own site, checks that
      VB-Audio signed it, and opens their setup.
   2. Approve the Windows prompt, then click **Install Driver** in VB-Audio's setup.
   3. **Restart your PC.** Cast then finds VB-CABLE by itself.

   If the button doesn't work, install it by hand: see [VBCABLE.md](VBCABLE.md#install-it-by-hand)
   (`docs\VBCABLE.md` in the Cast folder).
4. **Check your Windows sound devices** after the restart. VB-CABLE sometimes makes itself the default.
   In Windows Settings > System > Sound:
   - **Output** should be your speakers or headphones. If it is CABLE Input, you hear nothing.
   - **Input** should be your real mic, not CABLE Output.

## 2. Scan your mic

Open **Scan** and click **Start scan**. It takes about 40 seconds:

1. **Stay quiet** for 8 seconds. Don't type or talk, but leave the fan running if it normally runs.
2. **Read the text** on screen out loud for 18 seconds, at your normal distance and voice. Type a
   few words on your keyboard meanwhile, so Cast learns what isn't you.
3. **An AI listens** to eight versions of your recording and keeps the settings it rates best, for about 10 seconds.
   This all happens on your PC.

**Your mic** then shows an overall grade, what your mic does well, what holds it back, and what you can do
about it yourself. Nothing has changed yet. Click **Choose your sound**:

1. **Pick a vibe**, such as Warm and close or Clear and crisp. Not sure? Cast picks what suits your mic.
2. **Hear yourself** in three styles made for your mic. **Play my scan** uses what you just read, or click
   **Record yourself** to say something else (up to 10 seconds). Switch styles while it plays, and compare
   with **Before**. Everything plays equally loud.
3. Click **I like this one**, give it a name, and **Save and turn on**. Or **Fine-tune on Chain** first.

Your style goes on the wheel on Home. **My mic** is updated too, with only the fixes from the scan. The
recordings stay in memory and are deleted when you leave Scan. Scan again when you change your mic, room or
position.

If Cast was on, it switches off for the scan, and back on when you save or leave Scan.

## 3. Use Cast in your apps

Turn Cast on, then choose **CABLE Output (VB-Audio Virtual Cable)** as the microphone in each app:

- **Discord:** User Settings > Voice & Video > **Input Device**. Turn off Discord's own noise
  suppression, echo cancellation and automatic gain control: Cast already cleans your voice, and doing
  it twice sounds worse.
- **OBS Studio:** Settings > Audio > **Mic/Auxiliary Audio**, or add an **Audio Input Capture** source.
  Don't add your real mic as well, or you are recorded twice.
- **Zoom:** Settings > Audio > **Microphone**. Untick the automatic microphone volume, and set
  background noise suppression to **Low**.
- **Games and other apps:** choose CABLE Output wherever they ask for a microphone.

Apps only hear you while Cast is on. While it is off, CABLE Output is silent.

## 4. The screens

The bar on the left has **Home**, **Chain**, **Scan** and **Settings**. Below them you see whether Cast
is **Live**, **Muted**, on **Raw mic** or **Off**, which mic goes where, and a switch to turn it on or
off from any screen.

### Home

**The big button** in the middle shows what Cast is doing: **Live**, **Muted**, **Off** or **Raw**. Click it to
turn Cast on, to mute and to unmute. While Cast is live it also shows how much quieter your background noise
is. **Compare raw** sends your untouched mic until you click **Back to clean**. Other people hear that too.
**Hear yourself** plays your cleaned voice through whatever you are listening on. Headphones are best.

**The wheel** around it holds your styles. Click one to use it. **Add style** lets you choose which ones are
on the wheel (up to 8) and make your own:

- **New style**, **Edit** and **Make it mine** open the Chain screen. A new style starts as a copy of what you
  hear now: name it at the top, pick an icon, change what you like and click
  **Save as a new style**.
- Ready-made styles never change. If you adjust one, saving makes a new style.
- If you change a slider anywhere, Home shows **Changed, not saved**: save the changes, save them as a new style, or
  **Undo** them.
- To delete one of your own, open **Add style**. Apps that used it switch to Podcast.

| Style | For |
|---|---|
| **My mic** | Made from your last scan, for this mic in this room. Before your first scan, it opens Scan. |
| **Podcast** | Close and warm, with quieter breaths. |
| **Natural** | Takes the noise off and changes little else. |
| **Gaming** | Hardest on background noise, easy to follow. |
| **Streamer** | Loud and even, whispering or shouting. |
| **Meeting** | Clear on small speakers. |

**Your apps** gives an app its own style. Click **Add an app**, pick one of the apps you have open, then pick
a style. While that app listens to Cast it gets that style; afterwards Cast goes back to what you had on.
Click an app to change its style or remove it, or use the switch to pause them all. If you pick a style
yourself meanwhile, yours stays until an app joins or leaves.

**The four tiles** show:

- **Mic in:** how loud your mic is before Cast.
- **Voice out:** how loud your cleaned voice is.
- **Room noise:** the background noise left after Cast.
- **Delay:** how long your voice takes to pass through.

**Noise removal** at the bottom sets how far noise is turned down. **Overall strength** sets how strongly
the whole style works: **Light**, **Balanced** or
**Strong**.

### Chain

Every step your voice goes through, in order. You don't need this screen: Scan and the styles set all
of it. Each step has a short explanation, and all its controls. In **Tone**, drag
a column up to boost it or down to cut it, and double-click to set it back to zero.

The bar at the top shows the style you are changing. Your changes apply at once: **Save changes** keeps them, **Undo**
drops them.

### Settings

- **Sound path:**
  - **Microphone:** your real mic, or **Windows default** to follow Windows.
  - **Send clean voice to:** normally the virtual cable.
  - **Hear yourself through:** whatever Windows plays through, or a device you pick, and **How loud**.
    Headphones are best: on speakers, your mic picks the sound up again.
  - **Refresh list:** click it after plugging in a device.
- **Hotkeys** work everywhere, even in a game. Click one, then press the keys. Backspace clears it.

  | Hotkey | At first |
  |---|---|
  | **Mute or unmute** | Ctrl+Shift+M |
  | **Turn Cast on or off** | Ctrl+Alt+Shift+C |
  | **Next style on the wheel** | Ctrl+Alt+Shift+P |
  | **Push to talk** | Not set. Once set, you are muted unless you hold it. |

- **Noise engine:** which AI removes the noise.

  | Choice | Delay | Good for |
  |---|---|---|
  | **Best** | 10 ms | Most PCs. The default: natural voice, and good at typing. |
  | **Light** | 30 ms | Half the CPU, but rougher on quiet words. |
  | **Thorough** | 50 ms | Removes the most, but uses most of a CPU core. |
  | **Lightest** | 10 ms | Slow PCs: hardly any CPU. |
  | **None** | 0 ms | No AI, only the rest of the chain. |

- **Safety buffer:** 20 ms is right for most PCs. A larger one is steadier on a busy PC but adds delay.
- **Play the opening** shows the first-launch opening again. Cast has to be off, so its sound stays out of your mic.
- **Start with Windows** opens Cast quietly in the tray.
- **Pick up where you left off** turns Cast back on if it was on when you quit. On at first.
- **Keep running when the window closes** keeps Cast working in the tray. On at first.
- **Show a badge on screen while muted.**
- **Tell me about new versions** asks GitHub when Cast opens. It never installs anything by itself. Off
  at first.

### The tray icon

Closing the window doesn't stop Cast: it stays in the tray next to the clock. Click the icon to open the
window again. Right-click it for **Cast on**, **Mute**, **Style**, **Open Cast** and **Quit**.

## 5. When something is wrong

**Nobody hears me.**
- Does the bar on the left say **Live**? If it says **Muted**, click **Unmute** on Home. If push to talk
  is set, hold its key.
- Is **CABLE Output** the microphone in that app?
- Is **Send clean voice to** in Settings on the virtual cable?

**Home says "Apps can't hear Cast yet".** VB-CABLE isn't installed, or Windows doesn't see it yet. Click
**Install VB-CABLE**. If you just installed it, restart your PC.

**I can't hear anything on my PC.** VB-CABLE has probably become your default output. Set your speakers
or headphones back in Windows Settings > System > Sound.

**The scan says my mic is sending complete silence.** The mic is muted somewhere. Check:
- the mute button on your headset or its cable;
- that the mic isn't muted or at 0 in Windows Sound settings;
- that desktop apps may use the microphone, in Windows Settings > Privacy & security > Microphone.

**The scan says Windows audio enhancements are on.** Windows changes your voice before Cast gets it, and
the two fight each other. Go to Windows Settings > System > Sound > your mic > **Audio enhancements** and
choose **Off**. Then scan again.

**My voice crackles, or Cast says my PC couldn't keep up.**
1. In Settings, choose a larger **Safety buffer** (30 or 40 ms).
2. If that isn't enough, set **Noise engine** to **Lightest**, or close heavy programs.

**"Model not found".** A file is missing from the Cast folder. Run the Cast installer again.

**Check everything at once.** Open the Cast folder: press Win+R, type `%LOCALAPPDATA%\Cast` and press Enter.
Click the address bar, type `powershell` and press Enter. Then run:

```powershell
.\cast.exe doctor
```

It checks VB-CABLE, your mic, the AI models and how busy your PC is, and gives a one-line fix for each
problem.

## 6. Update or remove Cast

- **Update:** when there is a new version, Cast tells you as it opens. Click **Update now**: Cast downloads
  it, checks that it is really ours, closes for a moment and comes back with a list of what's new. Your
  settings and styles stay. You can also click **Check for updates** in Settings, turn the automatic check
  off there, or run a new installer yourself. If you use the zip, download the new zip.
- **Remove:** uninstall Cast in Windows Settings > Apps. Your styles and scans stay in `%APPDATA%\Cast`;
  delete that folder too if you want them gone. VB-CABLE is a separate program and stays
  installed: see [VBCABLE.md](VBCABLE.md#remove-it).
