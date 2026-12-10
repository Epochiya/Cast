# Shipping the "Cast Mic" virtual microphone on Windows

Research date: 2026-12-09. Research only; no driver code. Every claim has a source at the bottom.
**[unverified]** marks things no primary source confirmed (forum posts, vendor marketing, or general
knowledge), so check them before you spend money.

## TL;DR

- **The Virtual Audio Driver (VAD) we planned to bundle can't ship as-is.** It is MIT-licensed and
  still maintained, but its "signed" release only has a SignPath Authenticode signature. Windows 10
  1607+ and Windows 11 load *kernel* drivers only if Microsoft signed them. With Secure Boot on,
  users get **Code 52** unless they turn on test-signing. Its maintainer says they are "stuck in the
  attestation phase at Microsoft" for lack of funds. It also has no way to feed audio into its mic,
  which plays a test tone. Cast would have to change the driver anyway.
- **A custom kernel driver is the only supported way to get a real "Cast Mic" endpoint.** Windows
  has no user-mode API for creating one. Krisp, NVIDIA Broadcast and SteelSeries Sonar all ship their
  own signed virtual audio drivers.
- **For your own driver, use attestation signing in the Partner Center.** You need an **EV
  code-signing certificate** (about US$250–380 a year) plus a Partner Center hardware account. The
  account is free, but the forms ask for company details. Allow about 2–6 weeks for the paperwork,
  plus the driver work.
- **v1 recommendation: ship on VB-CABLE.** VB-Audio's licensing page explicitly allows bundling the
  standard VB-CABLE package "AS IS", including a silent install, as long as users can see it is
  VB-Audio donationware. Get that confirmed by email first: their general terms say otherwise.
- **Long term: build "Cast Mic" from VAD or Microsoft's SysVAD sample**, attestation-sign it, and
  switch the installer to it. Keep VB-CABLE as the fallback.

## 1. VirtualDrivers/Virtual-Audio-Driver

| Question | Finding |
|---|---|
| License | **MIT** (GitHub API). It derives from Microsoft's SysVAD / Simple Audio Sample (MS-PL), and `THIRD_PARTY_NOTICES.md` carries that attribution. |
| Maintenance | Active but small: 446 stars, 23 open issues. Last commit 2026-03-03, last push 2026-12-02. Four releases; the latest is **25.7.14 (2025-07-14)**. |
| Signing | Release 25.7.14 is "Virtual Audio Driver **Signed**", with "code signing provided by SignPath.io, certificate by SignPath Foundation". That is an ordinary Authenticode certificate, **not** Microsoft attestation or WHQL. The README still says "requires test signing to be enabled". Issues #13, #15 and #16 report **Code 52** ("Windows cannot verify the digital signature") on Windows 11 Home and Pro. The maintainer replied (#15, 2025-08-14): "All will work in test signing mode, but we're stuck in the attestation phase at Microsoft. Need to save some funds to complete." The INF also targets only `NTamd64.10.0...22000` (Windows 11), so Windows 10 refuses it (#23). |
| Feeding audio into the mic | **Not supported.** The mic plays a test tone. A loopback from the virtual speaker to the virtual mic (the VB-CABLE model) is an open feature request (#5), and #18 reports "blank audio from virtual mic". Cast needs a feed path: a loopback render endpoint, or a private IOCTL/shared-memory channel from the engine. Either one is a driver change, so it needs re-signing. |
| Rebrand to "Cast Mic", mic only | **Possible** under MIT. Change the strings in `Source/Main/VirtualAudioDriver.inx` (manufacturer, device description, endpoint names) and the topology/pin names, and drop the speaker filter. Cast still needs *some* way to feed the mic: either a render endpoint (for example a hidden-ish "Cast Mic (engine)") or a private interface. Any rebuild has to be signed under **your** Partner Center account. You can't reuse someone else's signature. |
| Silent install | `pnputil /add-driver cast.inf /install` stages the package, but it **can't create** the root-enumerated device a virtual driver needs (checked: pnputil on this PC has no add-device command). The installer must create the device itself: SetupAPI (`SetupDiCreateDeviceInfo` + `SetupDiCallClassInstaller(DIF_REGISTERDEVICE)` + `UpdateDriverForPlugAndPlayDevices`, which is what devcon does), or `SwDeviceCreate` with a persistent lifetime. DIFx is deprecated. Run elevated. |
| Silent uninstall | `pnputil /remove-device <instance id>`, then `pnputil /delete-driver oemNN.inf /uninstall /force` (find `oemNN` with `pnputil /enum-drivers`). |

**Bottom line:** VAD is a good *starting point for source code*, but we can't bundle it as-is
(unsigned for production, Windows 11 only, no mic feed). We would also depend on a maintainer who
can't pay for signing. They do advertise paid custom builds (contact@mikethetech.com), which is an
option if you'd rather pay than build.

## 2. Signing a kernel-mode audio driver today

**What Windows requires:** "Starting with Windows 10, version 1607, Windows will not load any new
kernel-mode drivers which are not signed by the Dev Portal." Cross-signed drivers load only on PCs
upgraded from older Windows, PCs **with Secure Boot off**, or drivers signed with certificates issued
before 29 July 2015. A plain Authenticode signature (SignPath, Azure Artifact Signing) is **not
enough** for a kernel driver.

| | Attestation signing | WHQL / WHCP (HLK) |
|---|---|---|
| What you do | Upload a CAB (signed with your EV cert) to the Partner Center hardware dashboard. Microsoft signs it without testing. | Run the Hardware Lab Kit tests on real test PCs, then submit the logs. |
| Works on | "Windows 10 Desktop and later"; kernel- and user-mode drivers. **Not** Windows Server 2016+. | All Windows versions, including Server. |
| Windows Update | Not for retail ("aren't published on Windows Update" except CoDev/test options). Fine for us: our installer ships it. | Yes. |
| Microsoft's label | "For testing purposes only" and "not Windows Certified". In practice many vendors ship attestation-signed drivers to retail desktops through their own installers, and they load with Secure Boot on **[unverified: no official page states retail support]**. Risk: Microsoft could tighten this later. | "Recommended". |
| Effort | Hours to a few days per submission. | Days to weeks: an HLK controller plus client PCs, and a long, finicky test list. |
| Cost | Free beyond the EV certificate. | Free beyond the EV certificate and test hardware. |

**EV certificate:**
- **Required** to register for the Windows Hardware Program: "You must have an extended validation
  (EV) code signing certificate … required for your request to be considered for approval."
  Attestation also "requires the use of an extended validation certificate". After registration,
  submissions may be signed with an EV or a registered Authenticode certificate.
- **Azure Artifact Signing (formerly Trusted Signing) does not count**: it is not in Microsoft's list
  of accepted CAs, and a Microsoft Q&A answer (April 2026) says it can't replace EV here
  **[community answer]**.
- Accepted CAs (Microsoft's list): Certum, DigiCert, GlobalSign, IdenTrust, Sectigo, SSL.com.
- **Individuals:** EV is normally for organizations. SSL.com sells an "EV Sole Proprietor" product
  ("No business entity required … validated as an individual under CA/B Forum EV sole-proprietor
  procedures") **[vendor claim; the CA/B guideline text wasn't verified]**. Separately, the Partner
  Center registration asks for "company information or D-U-N-S number" and a legal contact "with
  authority to sign agreements on behalf of your company". It doesn't exclude individuals, but it is
  written for companies. **Whether a person with no company can finish registration is unverified.**
  The safe route is a cheap registered sole proprietorship or LLC plus a free D-U-N-S number
  **[D-U-N-S issuance can take up to ~30 days; general knowledge]**.
- **Prices seen 2026-12-09:**
  - SSL.com EV (organization): $349 for 1 year, falling to $249/year on a 3-year term.
  - SSL.com EV Sole Proprietor: $359 for 1 year.
  - The key must live on a token or cloud HSM. SSL.com's YubiKey costs +$379, and they warn a YubiKey
    may not suit HLK signing. Alternatives are the eSigner cloud subscription (price not shown) or
    your own HSM.
  - Certum EV: from €329 (code only) or €379 (cloud).
  - Validation: SSL.com says 3–5 days, or 2 business days for +$599.
  - DigiCert, Sectigo and GlobalSign usually cost more **[unverified, not fetched]**.

**Windows 11 specifics:**
- Secure Boot is on for most Windows 11 PCs, so test-signing is not an option for users. Test-signing
  mode also shows a desktop watermark, and anti-cheat systems (Riot Vanguard, FACEIT and others)
  refuse to run in it **[general knowledge]**. That rules it out for a gaming audience.
- Memory integrity (HVCI) is on by default on new Windows 11 installs. The driver must be HVCI
  compatible: no executable non-paged pool, no writable+executable sections, built with a current
  WDK. Microsoft's HVCI compatibility page returned 404 during this research, so the exact checklist
  is **[unverified]**. Test with memory integrity on, and run the Driver Verifier and HLK "HyperVisor
  Code Integrity Readiness" test locally even if you don't submit for WHQL.

## 3. Alternatives

| Option | Effort | Cost | User experience | Risks |
|---|---|---|---|---|
| **A. VB-CABLE (bundled)** | Low: installer step plus device-name matching (Cast already targets it). | Free for donationware bundling. Volume licences only for corporate deployments (€2.50–3.61/unit). | Devices show as "CABLE Input" / "CABLE Output", not "Cast Mic". Users can rename the endpoint in Windows Sound settings. | VB-Audio's licensing page allows it, but Terms §3.1 says otherwise, so get written OK. Users who already have VB-CABLE for another app would share the cable. Can't rename the driver itself. Microsoft-signed status not confirmed from a primary source, though it is used widely with Secure Boot on **[unverified]**. |
| **B. VB-CABLE (user installs it)** | Lowest. | Free. | Extra download and reboot, a worse first run. | Same naming issue; more users drop off during setup. |
| **C. Own driver from VAD / SysVAD, attestation-signed** | High: kernel C/C++, a feed path, HVCI testing, installer device creation. Several weeks for a non-driver developer. | EV cert $250–380/yr; Partner Center free; optional company and D-U-N-S fees. | Best: one "Cast Mic" device, installed silently. | Kernel bugs mean blue screens. Attestation is officially "for testing". Each driver change needs re-signing. |
| **D. Pay VirtualDrivers for a custom signed build** | Low for you. | Unknown; quote needed. | Same as C. | Depends on a third party that hasn't finished attestation for its own driver. Signing identity is theirs. |
| **E. Commercial SDK (e.g. Thesycon Virtual Audio Driver SDK)** | Medium. | Commercial licence, usually four to five figures **[unverified]**. | Same as C. | Cost; conflicts with open-source intent. |
| **F. APO on the real mic** | High and fragile. | Same EV/Partner Center path, and HLK is expected. | Apps keep the real mic, with no device to pick. | See below. **Not viable** for Cast. |
| **G. User-mode virtual endpoint** | n/a | n/a | n/a | **Doesn't exist.** Windows only enumerates kernel audio devices, and Microsoft's samples (SysVAD, SimpleAudioSample, ACX) are all kernel drivers. |

**Why the APO route (F) doesn't fit Cast:**
- An APO is a COM DLL that runs in **audiodg.exe** in real time. Its methods "must not block, use
  paged memory, or call any blocking system routines", and APOs "should not introduce significant
  latency". A 40 ms-lookahead DeepFilterNet3 plus Cast's 14-stage chain and watchdog doesn't fit
  there. The Tauri UI and model hosting would have to live outside it with IPC.
- APOs are installed by the **device's own driver package or extension INF**. Microsoft: "The new
  componentized APO design does not allow for an APO to be registered globally". Each driver
  registers its own, so Cast would need an extension INF per mic model or class. New Windows 11 APOs
  must pass HLK.
- The Equalizer APO trick (writing registry keys on any endpoint) is unsupported. It historically
  needed `DisableProtectedAudioDG` (unsigned APO) and breaks protected audio, and Equalizer APO is
  GPLv2.
- APOs are **bypassed by WASAPI exclusive mode** (Equalizer APO docs: "APIs like ASIO or WASAPI
  exclusive mode can't be used"; Microsoft's exclusive-mode page wasn't available). SFX/MFX APOs can
  also be skipped for RAW streams, though EFX always runs.

**How the big products do it:** each ships its own **signed kernel virtual audio driver**.
- Krisp installs "Krisp Microphone" / "Krisp Speaker" devices **[third-party reviews; Krisp help
  center lists "Missing Krisp audio device" articles]**.
- NVIDIA: "NVIDIA Broadcast works by creating a virtual Windows camera, microphone, or speaker".
- SteelSeries Sonar ships `steelseries-sonar-vad.inf` (a driver under "Sound, video and game
  controllers", per its support page) and also a separate "Sonar APO" component **[driver-database
  mirrors]**.

These companies sign through their own Partner Center accounts (WHQL or attestation; which one isn't
public).

## 4. Recommendation

**v1: ship on VB-CABLE (option A), with a fallback to B.**

1. Email VB-Audio (vb-audio.com/Services/contact.htm). Describe Cast as a free, open-source app and
   ask them to confirm in writing that you may bundle VBCABLE_Driver_Pack "AS IS" and install it
   silently, and what credit text and installer flags they want. The licensing page already says
   yes; the email resolves the conflict with Terms §3.1.
2. In the installer, run the VB-CABLE setup unchanged, credit "www.vb-cable.com – VB-CABLE is a
   donationware", and skip it if VB-CABLE is already installed. Without the OK from step 1, link to
   the VB-CABLE download page instead.
3. In the app, keep looking for the output device by name: `Cast Mic` first, then `CABLE Input`. Tell
   the user to pick **"CABLE Output"** in Discord/OBS, and optionally guide them to rename it to "Cast
   Mic" in Windows Sound settings (a normal Windows feature; ask VB-Audio if they mind).

**Long term (v1.x): your own "Cast Mic" driver (option C), attestation-signed.** Steps in order, with
waiting times:

1. **Decide the legal identity (week 0).** The Partner Center asks for a company. A sole
   proprietorship or LLC is the safe path, but check local rules and costs. Try SSL.com's EV Sole
   Proprietor only if you stay an individual, and ask Partner Center support first whether an
   individual account is accepted **[unverified]**.
2. **Get a D-U-N-S number** (free from Dun & Bradstreet; up to ~30 days) **[general knowledge]**.
3. **Buy an EV code-signing certificate** from a Microsoft-listed CA: SSL.com (EV $349/yr, $249/yr on
   3 years) or Certum (from €329). Pick cloud signing (eSigner, Certum cloud) to avoid a $379
   hardware token. Validation takes 3–5 days, longer if documents are missing.
4. **Create a Microsoft Entra ID tenant and Partner Center account, and register for the Windows
   Hardware Program** (free). Sign the file Microsoft gives you with the EV cert to prove identity.
   Approval takes days.
5. **Build the driver in parallel with steps 1–4.** Do it in a separate repo or folder, since it
   isn't part of the Rust app:
   - fork VAD (MIT) or SysVAD (MS-PL)
   - one capture endpoint named "Cast Mic"
   - a feed path from the engine (loopback render endpoint or IOCTL ring buffer)
   - an INF targeting `NTamd64.10.0...19041` so Windows 10 2004+ works
   - test in a VM with test-signing, then with HVCI and Driver Verifier on
6. **Submit for attestation:** make a CAB, sign it with the EV cert, upload it. Turnaround is
   typically hours to a day or two. Download the Microsoft-signed package.
7. **Installer:** stage with `pnputil /add-driver`, create the root device (SetupAPI or
   `SwDeviceCreate`), and uninstall with `pnputil /remove-device` + `/delete-driver`. Keep the
   VB-CABLE path as the fallback.
8. **Later, optionally:** WHQL via HLK if Microsoft restricts attestation, or for Windows Update
   distribution.

**Rough total for the long-term path:** about $250–400 a year, plus company or registration fees
where you live. Expect 2–6 weeks of mostly waiting (D-U-N-S, EV validation, Partner Center approval),
running in parallel with the driver work.

## Sources

Primary (official docs and repos):
- Virtual Audio Driver repo, README, releases, and issues #5, #6, #13, #15, #16, #18, #23 and #25 (read via the GitHub API, 2026-12-09): https://github.com/VirtualDrivers/Virtual-Audio-Driver
- Kernel-mode code signing policy: https://learn.microsoft.com/en-us/windows-hardware/drivers/install/kernel-mode-code-signing-policy--windows-vista-and-later-
- Driver code signing requirements (EV, accepted CAs): https://learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/code-signing-reqs
- Attestation signing: https://learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/code-signing-attestation
- Driver signing offerings (attestation vs. WHCP table): https://learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/driver-signing-offerings
- Register for the Hardware Program: https://learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/hardware-program-register
- Azure Artifact Signing overview and trust models: https://learn.microsoft.com/en-us/azure/artifact-signing/overview , https://learn.microsoft.com/en-us/azure/artifact-signing/concept-trust-models
- APO architecture: https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/audio-processing-object-architecture
- Implementing APOs: https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/implementing-audio-processing-objects
- Windows 11 APO APIs: https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/windows-11-apis-for-audio-processing-objects
- Audio signal processing modes: https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/audio-signal-processing-modes
- Windows driver samples, audio folder (sysvad, simpleaudiosample, Acx): https://github.com/microsoft/Windows-driver-samples/tree/main/audio
- VB-CABLE licensing (bundling "AS IS", silent install): https://vb-audio.com/Services/licensing.htm
- VB-Audio Terms of use (§3.1, §3.4): https://shop.vb-audio.com/en/content/3-Terms-of-use
- VB-CABLE download: https://vb-audio.com/Cable/
- NVIDIA Broadcast setup guide: https://www.nvidia.com/en-us/geforce/guides/broadcast-app-setup-guide/
- SteelSeries "Sonar Virtual Devices Not Appearing": https://support.steelseries.com/hc/en-us/articles/29437606008973-Sonar-Virtual-Devices-Not-Appearing
- `pnputil /?` on Windows 11 build 26300 (local check, 2026-12-09)

Secondary (vendor marketing, community, mirrors):
- SSL.com EV Sole Proprietor: https://www.ssl.com/products/software-integrity/code-signing/ev-sole-proprietor/
- SSL.com EV (organization): https://www.ssl.com/products/software-integrity/code-signing/ev/
- Certum code signing shop: https://shop.certum.eu/code-signing.html
- Microsoft Q&A, Trusted Signing vs. EV for the Hardware Program: https://learn.microsoft.com/en-us/answers/questions/5866910/hardware-program-verification-using-azures-trusted
- Equalizer APO project and wiki: https://sourceforge.net/projects/equalizerapo/ , https://sourceforge.net/p/equalizerapo/wiki/Documentation/
- Scream (MS-PL; signed for Windows 10 only, test-signing on Windows 11): https://github.com/duncanthrax/scream
- Thesycon Virtual Audio Driver SDK: https://www.thesycon.de/eng/virtual_audiodriver.shtml
- Sonar driver INF name (driver-database mirror): https://treexy.com/products/driver-fusion/database/sound-video-and-game-controllers/steelseries/sonar-virtual-audio/
- Krisp virtual devices (third-party review): https://nubiapage.com/krisp-review-2026-windows-login-app-window-download-user-experience-and-faqs/
- Windows has no user-mode endpoint API (OBS issue discussion): https://github.com/obs-rust/obs-studio/issues/3183

Couldn't be read (404): Microsoft's HVCI driver-compatibility page, the APO requirements page, the
WASAPI exclusive-mode page, and the ACX overview. The points that depend on them are marked
unverified above.
