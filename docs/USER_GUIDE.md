# Cast user guide

Cast makes any microphone sound clearer: it removes background noise, evens out your level and
tone, and passes the result to Discord, OBS, Zoom or games as a microphone. Everything runs on your
PC: no account, no telemetry.

```
your mic -> Cast -> virtual cable "CABLE Output" -> Discord / OBS / Zoom / games
```

## 1. Install

1. **Install Cast.** Download `Cast-<version>-windows-x64-setup.exe` from the Releases page and run
   it. It installs for your Windows user only, so it doesn't ask for an administrator password.
   - Cast isn't code-signed yet, so Windows may show **"Windows protected your PC"**. Click
     **More info**, then **Run anyway**.
   - When it finishes, the installer asks whether to open the VB-CABLE download page. Say yes
     unless you already have VB-CABLE.
2. **Install VB-CABLE** (free virtual cable by VB-Audio; Cast doesn't include it):
   1. Download the zip from https://vb-audio.com/Cable/ and **extract all files** to a folder.
   2. Right-click `VBCABLE_Setup_x64.exe`, choose **Run as administrator**, and follow
      the setup.
   3. **Restart your PC.**
   4. After the restart, check Windows Sound settings:
      - **Output:** your speakers or headphones are still the default. VB-CABLE sometimes makes
        itself the default, and then you hear nothing.
      - **Input:** your real mic is the default, not "CABLE Output".

   More detail is in `docs\VBCABLE.md` in the Cast folder.
3. **Start Cast** from the Start menu (it's called **Cast**).

## 2. First run: scan your mic

On the **Home** screen, click **Scan my mic**. It takes about half a minute:

1. **Quiet** (8 seconds): stay silent and leave your usual background noise as it is (fan, PC). Cast
   listens to your room.
2. **Read aloud** (about 18 seconds): read the text on screen at your normal distance and voice.
3. **Results**:
   - **Grades:** an overall grade, plus one each for Noise, Room (echo), Tone, Level and Mic
     (how much of the frequency range your mic captures).
   - **Hear the difference:** play your scan recording **Raw** or as **Cast** processed it.
   - **What Cast did:** the settings it chose, in plain words.
   - **Tips:** things software can't fix, such as "move closer" or "turn the input gain down".

Click **Use these settings** to keep them. They become the **My mic (scanned)** preset. Scan again
whenever you change mic, room or position.

## 3. Use Cast as your mic in apps

Turn Cast on (the big power button on Home), then pick **CABLE Output (VB-Audio Virtual Cable)** as
the microphone in each app:

- **Discord:** User Settings > **Voice & Video** > **Input Device**: CABLE Output.
  - Turn off Discord's own **Noise Suppression**, **Echo Cancellation** and **Automatic Gain
    Control**. Cast already does this, and doing it twice sounds worse.
- **OBS Studio:** Settings > **Audio** > **Mic/Auxiliary Audio**: CABLE Output. (Or add a source:
  **+** > **Audio Input Capture** > CABLE Output.) Don't also add your real mic, or you'll be
  recorded twice.
- **Zoom:** Settings > **Audio** > **Microphone**: CABLE Output.
  - Untick **Automatically adjust microphone volume**.
  - Set **Suppress background noise** to **Low**, so Zoom doesn't process your voice a second time.
- **Games and other apps:** choose CABLE Output wherever they ask for a microphone.

Cast must be **on** for apps to hear you. When it's off, CABLE Output is silent.

## 4. The Home screen

**Power button and status.** Turns Cast on and off. When it's live, it shows which mic goes to
which output.
- **Loudness** shows your level in LUFS. Around −16 is typical for voice.
- **The meters** show your voice before (input) and after Cast (output).
- **Compressor / Limiter** show how much they are turning loud moments down.
- **Auto gain** shows how much Cast is raising or lowering your overall level.

The bar at the top shows **Latency** (total delay), **AI CPU**, the **Engine** in use and any
**Dropouts**.

**Sound panel:**
- **Preset:** the starting point for your sound.
  - **My mic (scanned):** what Mic Scan chose for your mic; appears after your first scan.
  - **Podcast:** full, polished voice (the default).
  - **Natural:** lighter touch, closer to your raw voice.
  - **Gaming:** strong noise cut, clear and present, keeps the level steady.
  - **Streamer:** louder, more compressed, more "radio".
  - **Meeting:** clear speech, less boom, moderate level.
  - **Off:** noise removal only, no other processing.
  - **Custom:** appears when you change anything on the Chain screen.
- **Intensity:** how strongly the preset is applied. **Subtle** is half strength, **Balanced** is
  normal, **Broadcast** is one and a half times.
- **Noise removal** (change it while Cast is off):
  - **Best quality** (default): DeepFilterNet, 30 ms delay.
  - **Low latency:** 10 ms, but uses much more CPU.
  - **Lightest:** RNNoise, 10 ms, almost no CPU.
  - **Off:** no noise removal.
- **Remove other voices:** turns down people talking near you. Adds 13 ms, and the very top of your
  own voice (above 8 kHz) is reduced along with them.
- **Scan my mic:** runs Mic Scan (section 2).

**Devices panel:** change these while Cast is off.
- **Microphone:** your real mic, or **Windows default**. "(no 48 kHz)" means that mic must be set to
  48000 Hz first (see Troubleshooting).
- **Send to:** where Cast's output goes. Normally **Cast Mic (CABLE Input …)**. Without VB-CABLE
  you can choose headphones to hear Cast, but not speakers, or your mic picks the sound up again.
- **Refresh:** reloads the list after you plug in a device.

## 5. Chain and Settings

**Chain** shows every processing stage in order, each with an on/off switch, a one-line
explanation and its main control:
1. Input gain
2. Noise removal
3. Other voices
4. Rumble filter
5. Hum removal
6. Expander
7. Pop filter
8. EQ
9. De-esser
10. Compressor
11. Tone
12. Breath control
13. Auto gain
14. Limiter

Changes apply live and switch you to the **Custom** preset. You don't need this screen: Mic Scan
and the presets set all of it.

**Settings:**
- **Latency:** how much audio Cast queues before your virtual mic.
  - **10 ms:** lowest delay, may crackle on a busy PC.
  - **20 ms:** recommended.
  - **30 ms:** safer on slower PCs.
  - **40 ms:** most stable.

  A change applies the next time you turn Cast on.
- **Hear yourself:** plays your processed voice into **headphones** so you hear what others hear.
  Pick the headphones and a level.
- **Where things are kept:** your scanned preset and per-mic profiles are in `%APPDATA%\Cast`.
  Uninstalling Cast leaves this folder alone.

## 6. Troubleshooting

**Nobody hears me.**
- Is Cast on (the dot next to "Cast" is lit and Home says "Cast is live")?
- Does the app use **CABLE Output** as its mic?
- On Home, is **Send to** set to Cast Mic / CABLE Input?

**The scan says my mic is sending complete silence.** Your mic is muted somewhere: Cast sees exact
digital zeros, which a real room never produces. Check:
- the mute button on your headset or its cable;
- that the mic isn't muted or at 0 in Windows Sound settings;
- Settings > Privacy & security > **Microphone**: let desktop apps use the microphone.

**The scan says Windows audio enhancements are on.** Windows is processing your voice before Cast
does, and the two fight each other. Turn them off in Settings > System > Sound > your mic >
**Audio enhancements: Off**, then scan again.

**Crackles, gaps or a "Dropouts" badge.** Your PC is too busy for the current buffer. Try these in
order:
1. In **Settings > Latency**, choose **30 ms** or **40 ms**, then turn Cast off and on.
2. If the **Engine** badge says "(fallback)", the AI couldn't keep up and Cast switched to the
   lighter engine by itself. Choose **Lightest** under Noise removal, or close heavy apps.

**"Can't run at 48 kHz" / "(no 48 kHz)".** Cast works at 48 kHz. Press Win+R and type `mmsys.cpl`.
Open the device (Recording tab for mics, Playback tab for CABLE Input), then go to **Properties >
Advanced** and set **Default Format** to a **48000 Hz** option.

**VB-CABLE warning on Home.** VB-CABLE isn't installed or Windows doesn't see it. Install it
(section 1) and restart.

**Check everything at once: `cast doctor`.** In the Cast folder (`%LOCALAPPDATA%\Cast` after
installing), open a terminal and run:

```
.\cast.exe doctor
```

It checks that both VB-CABLE ends exist and run at 48 kHz, that you have a usable mic, that the AI
model files are present, and how busy your CPU is. Each problem comes with a one-line fix.
