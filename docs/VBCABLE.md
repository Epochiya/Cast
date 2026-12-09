# VB-CABLE as Cast's virtual mic (v1)

Until Cast has its own signed "Cast Mic" driver (researched in `docs/DRIVER.md`, PR #1), Cast writes into
[VB-CABLE](https://vb-cable.com), a free virtual audio cable by VB-Audio:

```
real mic -> Cast -> "CABLE Input" (playback device) ==cable==> "CABLE Output" (recording device) -> Discord / OBS / games
```

VB-CABLE is donationware by VB-Audio Software (www.vb-cable.com). VB-CABLE is a donationware, all
participations are welcome.

Run `cast doctor` after installing: it checks both cable ends, their sample rate, your mic and
the model files, and prints a fix for anything wrong.

## Install

From VB-Audio's [download page](https://vb-audio.com/Cable/) and
[reference manual](https://vb-audio.com/Cable/VBCABLE_ReferenceManual.pdf) (revision 3, Oct 2024):

1. Download `VBCABLE_Driver_Pack*.zip` from https://vb-audio.com/Cable/ and **extract all files**
   to a local folder. The setup "cannot be launched directly from the zip package".
2. Right-click the setup and choose **Run as administrator**:
   - `VBCABLE_Setup_x64.exe` on 64-bit Windows (x64 and Arm64; the manual says the setup picks the
     right driver)
   - `VBCABLE_Setup.exe` on 32-bit Windows
3. Follow the prompts, then **restart the PC**. VB-Audio: "Restart your computer after installation
   (Restart after uninstallation too)."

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
- Interactive uninstall: run the same setup again as administrator; when VB-CABLE is already
  installed it offers to remove it (reference manual, "Uninstall VB-Cable"). If the devices are
  still there after a restart, remove them in Device Manager.

The draft email below asks VB-Audio to confirm the switches. **Don't ship a silent install
until they reply.** Until then, Cast's installer should open the download page, and `cast doctor`
tells the user what is missing.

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
- Both ends run at stereo 48 kHz by default on Windows 10/11, which is what Cast wants. If `cast
  doctor` reports another rate, press Win+R, run `mmsys.cpl`, select the device (Playback tab for
  CABLE Input, Recording tab for CABLE Output), then go to Properties > Advanced > Default Format and
  choose 48000 Hz.
- Optional: you can rename **CABLE Output** to **Cast Mic** so it is easier to find in apps. In
  `mmsys.cpl` > Recording, choose CABLE Output > Properties and type the new name in the General tab.
  Cast doesn't do this for you: Microsoft documents endpoint properties as ones clients "can read …
  but should not set", and writing them needs admin rights. `cast doctor` still recognises the
  cable after a rename.

## Pick it in your apps

Start Cast first (`cast run`), then:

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

## Draft email to VB-Audio (for you to send; not sent)

Send it through VB-Audio's contact page: https://vb-audio.com/Services/contact.htm. Fill in the
bracketed parts.

> **Subject:** Permission to bundle VB-CABLE with Cast, a free open-source mic enhancer
>
> Hello,
>
> I'm [your name], the developer of Cast, a free and open-source microphone enhancer for Windows
> ([repository link once public]). Cast cleans up the user's real microphone locally with AI noise
> removal and processing, and sends the result to a virtual microphone that Discord, OBS and games
> can select. It's a one-person project: no company, no price, no ads, no telemetry.
>
> Cast uses VB-CABLE as that virtual microphone: it plays into "CABLE Input", and users pick "CABLE
> Output" in their apps. Your licensing page says the standard VB-CABLE package may be distributed
> "AS IS" with an application, including through a silent installation, as long as users can see
> that VB-CABLE is VB-Audio donationware. Your Terms of Use (section 3.1) seem to say otherwise, so
> I'd like your written confirmation before I ship anything.
>
> Could you please confirm or answer:
>
> 1. May Cast's installer include the unmodified VBCABLE_Driver_Pack and run its setup as part of
>    installing Cast (free, open-source, individual end users)?
> 2. Which credit and donation text should appear, and where (installer, app's About screen,
>    website)? I plan to show "VB-CABLE by VB-Audio Software, www.vb-cable.com. VB-CABLE is a
>    donationware, all participations are welcome," with a link to your donation page.
> 3. What are the supported command-line switches for silent install and uninstall? I've seen
>    "-i -h" mentioned on your forum; is there an uninstall equivalent (e.g. "-u -h")?
> 4. If VB-CABLE is already installed (for example for another app), should Cast skip installing it,
>    and should Cast's uninstaller leave it in place?
> 5. Is it OK for Cast to suggest that users rename "CABLE Output" to "Cast Mic" in Windows Sound
>    settings, or would you prefer the VB-CABLE name stays visible?
>
> If a distributor licence or a different arrangement is needed instead, please let me know what
> that would involve.
>
> Thank you for VB-CABLE, and for your time.
>
> Best regards,
> [your name]
> [contact email]

## Sources

- VB-CABLE download page: https://vb-audio.com/Cable/
- VB-CABLE reference manual, revision 3 (Oct 2024): https://vb-audio.com/Cable/VBCABLE_ReferenceManual.pdf
- VB-Audio licensing ("VB-CABLE Distribution with another product"): https://vb-audio.com/Services/licensing.htm
- VB-Audio Terms of Use (§3.1, §3.4): https://shop.vb-audio.com/en/content/3-Terms-of-use
- VB-Audio forum threads on silent install (unverified, read via search snippets): https://forum.vb-audio.com/viewtopic.php?p=6681 , https://forum.vb-audio.com/viewtopic.php?p=7128
- Microsoft, `IMMDevice::OpenPropertyStore` (non-admin clients are read-only): https://learn.microsoft.com/en-us/windows/win32/api/mmdeviceapi/nf-mmdeviceapi-immdevice-openpropertystore
- Microsoft, Device Properties ("Clients can read these properties, but should not set them"): https://learn.microsoft.com/en-us/windows/win32/coreaudio/device-properties
