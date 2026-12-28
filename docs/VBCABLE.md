# VB-CABLE as Cast's virtual mic (v1)

Until Cast has its own signed "Cast Mic" driver (see [DRIVER.md](DRIVER.md)), Cast writes into
[VB-CABLE](https://vb-cable.com), a free virtual audio cable by VB-Audio:

```
real mic -> Cast -> "CABLE Input" (playback device) ==cable==> "CABLE Output" (recording device) -> Discord / OBS / games
```

VB-CABLE is donationware by VB-Audio Software (www.vb-cable.com). VB-CABLE is a donationware, all
participations are welcome.

Run `cast doctor` after installing: it checks both cable ends, their sample rate, your mic and
the model files, and prints a fix for anything wrong.

## Install

### From Cast (the normal way)

Without VB-CABLE, Cast's Home screen shows **Install VB-CABLE**:

1. Click it. Cast downloads VB-Audio's own package from their site, checks that VB-Audio signed the
   setup, and opens it. If the signature is wrong, Cast doesn't open it.
2. Approve the Windows prompt, then click **Install Driver** in VB-Audio's setup.
3. **Restart the PC.** Cast then finds VB-CABLE by itself.

Cast doesn't ship VB-CABLE or install it silently: you see and click VB-Audio's own setup.

### Install it by hand

Use this if the button doesn't work, or without the app. From VB-Audio's
[download page](https://vb-audio.com/Cable/) and
[reference manual](https://vb-audio.com/Cable/VBCABLE_ReferenceManual.pdf) (revision 3, Oct 2024):

1. Download `VBCABLE_Driver_Pack*.zip` from https://vb-audio.com/Cable/ and **extract all files**
   to a local folder. The setup "cannot be launched directly from the zip package".
2. Right-click the setup and choose **Run as administrator**:
   - `VBCABLE_Setup_x64.exe` on 64-bit Windows (x64 and Arm64; the manual says the setup picks the
     right driver)
   - `VBCABLE_Setup.exe` on 32-bit Windows
3. Click **Install Driver**, then **restart the PC**. VB-Audio: "Restart your computer after installation
   (Restart after uninstallation too)."

### Remove it

Run the same setup again as administrator. If VB-CABLE is installed, it offers to remove it (reference
manual, "Uninstall VB-Cable"). Restart afterwards. If the devices are still there, remove them in Device
Manager. Uninstalling Cast leaves VB-CABLE in place.

### Silent install / uninstall (for Cast's future installer)

VB-Audio's own documentation (download page, licensing page, reference manual) does **not**
publish command-line switches. Their [licensing page](https://vb-audio.com/Services/licensing.htm)
says VB-CABLE "may also be embedded in your installer and deployed through a silent installation
process", but it doesn't say how.

What is known, **unverified** (VB-Audio forum posts seen only as search snippets; the forum
blocks automated reading):

| Action | Command (run elevated, from the extracted folder) | Source |
|---|---|---|
| Install | `VBCABLE_Setup_x64.exe -i -h` | VB-Audio forum, [thread 1](https://forum.vb-audio.com/viewtopic.php?p=6681) and [thread 2](https://forum.vb-audio.com/viewtopic.php?p=7128) |
| Uninstall | `VBCABLE_Setup_x64.exe -u -h` | not found in any source; assumed from the install switch |

- Even with `-i -h`, Windows still shows its **"Would you like to install this device software?"**
  security prompt. On the forum, VB-Audio's developer is quoted as saying it is probably not
  possible to install a driver without asking for user agreement.
- A restart is still needed afterwards.

Cast does not install VB-CABLE silently. Its installer only mentions VB-CABLE, and the app offers to
install it with the button above.

## What you see afterwards

- **Sound settings > Output** gains **CABLE Input (VB-Audio Virtual Cable)**. That is where Cast
  sends its processed audio. On Windows 10/11 there may also be a 16-channel "CABLE In 16ch" line
  out; Cast doesn't use it.
- **Sound settings > Input** gains **CABLE Output (VB-Audio Virtual Cable)**. That is "Cast Mic":
  pick it in your apps.
- Windows 10/11 may make VB-CABLE the **default** playback and recording device right after
  installing (reference manual, "Set VB-Cable as default device"). If you suddenly hear nothing, set
  your speakers or headphones back as the default output. Keep your real mic as the default input,
  or pass `--input` to `cast run`. `cast doctor` warns about both.
- Both ends run at stereo 48 kHz by default on Windows 10/11, which is best for Cast (it converts other
  rates, with a small quality loss). If `cast doctor` reports another rate, you can press Win+R, run `mmsys.cpl`, select the device (Playback tab for
  CABLE Input, Recording tab for CABLE Output), then go to Properties > Advanced > Default Format and
  choose 48000 Hz.
- Optional: you can rename **CABLE Output** to **Cast Mic** so it is easier to find in apps. In
  `mmsys.cpl` > Recording, choose CABLE Output > Properties and type the new name in the General tab.
  Cast doesn't do this for you: Microsoft documents endpoint properties as ones clients "can read …
  but should not set", and writing them needs admin rights. `cast doctor` still recognises the
  cable after a rename.

## Pick it in your apps

Turn Cast on first, then:

**Discord:** User Settings > Voice & Video.
- Set **Input Device** to **CABLE Output (VB-Audio Virtual Cable)**.
- Turn off Discord's own **Noise Suppression**, **Echo Cancellation** and **Automatic Gain Control**.
  Cast already does that work, and processing twice makes voices sound worse.
- Use "Let's Check" to hear yourself.

**OBS Studio:** either
- Settings > Audio > Global Audio Devices > **Mic/Auxiliary Audio** = **CABLE Output (VB-Audio
  Virtual Cable)**, or
- Sources > **+** > **Audio Input Capture** > Device = **CABLE Output (VB-Audio Virtual Cable)**.

Don't add your real mic to OBS as well, or you'll capture it twice.

**Games and other apps:** choose **CABLE Output** wherever the app asks for a microphone or input
device.
