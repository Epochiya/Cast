# Code signing

Research date: 2026-12-10. Today every Cast release is **unsigned**: Windows SmartScreen shows
"Windows protected your PC" and users must click **More info > Run anyway**. `release.yml` is ready
to sign. Once you have a certificate, signing is a matter of adding repository secrets, with no
code changes.

## Which certificate for what

| What | Needs | Why |
|---|---|---|
| `CastApp.exe`, `cast.exe`, the installer (now) | **OV** code signing, or **Azure Artifact Signing** (EV works too but buys nothing extra) | Authenticode signature, so users see a named publisher instead of "Unknown publisher" and SmartScreen can build reputation. |
| The future "Cast Mic" kernel driver ([DRIVER.md](DRIVER.md)) | An **EV** certificate to register for Microsoft's Hardware Program, then **Microsoft attestation signing** | Windows 10 1607+ loads only kernel drivers signed by Microsoft. Your own certificate signs the submission; Microsoft signs the driver. |

**SmartScreen facts** (Microsoft, 2026):
- "EV certificates no longer bypass SmartScreen." Every new certificate, OV or EV, starts with no
  reputation and earns it as people download and run the signed files.
- Microsoft: "Paying a premium for EV solely to avoid SmartScreen warnings is no longer justified."
- OV certificates are "functionally equivalent to Azure Artifact Signing for SmartScreen purposes."
- "Artifact Signing does not provide instant SmartScreen trust."
- Signing still matters: an unsigned exe never builds reputation, and users see "Unknown
  publisher".

**Keys are on hardware now:** "As of June 2023, the CA/Browser Forum requires private keys for OV
certificates to be stored on a hardware security module (HSM) or hardware token." EV already
required this. So a new OV or EV certificate comes on a USB token or in a cloud HSM, not as a .pfx
file. A USB token can't be used from GitHub's cloud runners: for CI you need a **cloud** HSM or
Azure Artifact Signing.

## Options, cheapest first

| Option | Cost | Who can get it | Works in GitHub Actions | Notes |
|---|---|---|---|---|
| **SignPath Foundation** (free for open source) | Free | Open-source projects that qualify (needs an OSI license) | Yes, through SignPath's own GitHub integration (not wired here) | OV-level. The repo is public now, but **no license is chosen yet**, which blocks this. The Virtual Audio Driver project uses it (DRIVER.md). |
| **Azure Artifact Signing** (formerly Trusted Signing) | About **$9.99/month** (Basic, 5,000 signatures/month) | Organizations in the US, Canada, EU, UK, Australia, NZ, Japan, South Korea, Singapore, Switzerland, Norway, Israel; **individuals in the US or Canada only** | Yes: mode `artifact` below | Microsoft-run. Certificates live 3 days, so every signature is timestamped. Not EV, so it **can't** be used for the driver's Hardware Program registration. |
| **OV certificate** in a cloud HSM | Typically **$150–300/year** (Microsoft's figure), plus cloud HSM costs | Organizations; some CAs also validate individuals | Yes, if the key is in **Azure Key Vault** (mode `keyvault`). A CA's own cloud (SSL.com eSigner, DigiCert KeyLocker) would need its own CLI in `sign.ps1`. | Bring-your-own-HSM key attestation: SSL.com lists $75 for Azure Key Vault Premium / Managed HSM. |
| **EV certificate** in a cloud HSM | **$400+/year** (Microsoft); SSL.com EV $349 for 1 year ($249/year on 3 years), EV Sole Proprietor $359; Certum EV from €329 | Organizations; SSL.com sells an "EV Sole Proprietor" product [vendor claim, see DRIVER.md] | Yes, in Azure Key Vault (mode `keyvault`) | **The one certificate that also covers the driver**: the Hardware Program requires EV. If the driver is coming, buy EV once and use it for both. |
| **.pfx file** | Free (self-signed) | Anyone | Yes: mode `pfx` | Only for **testing** the pipeline: a self-signed certificate isn't trusted by other PCs. An OV .pfx issued before June 2023 would also work until it expires. |

Prices are from Microsoft's code-signing options page and the vendor pages listed in DRIVER.md
(seen 2026-12-09/10); check before buying.

## Recommendation

1. **Now, while the driver is far off:**
   - If you're in the US or Canada, use **Azure Artifact Signing**: about $120/year, no hardware,
     and it plugs straight into this workflow.
   - Otherwise, once a license is chosen, apply to **SignPath Foundation** (free).
2. **When you start the driver** (DRIVER.md, long-term path): buy an **EV certificate with its key
   in Azure Key Vault**. Use it for Partner Center registration and switch the app to mode
   `keyvault`, so you run one certificate instead of two.

## How release.yml signs

`.github/release/sign-setup.ps1` picks a mode from the secrets that exist (first match wins), and
`.github/release/sign.ps1` signs files with it:
- the exes for the zip, right after `cargo build`;
- inside the installer: Tauri's bundler calls the same script through `bundle.windows.signCommand`
  for the files it packs (the rebuilt `CastApp.exe`, the `cast.exe` sidecar) and for the
  installer;
- then the installer once more, in case the bundler left it unsigned.

The log prints each file's signature status.

**With no secrets, mode is `none`:** every signing call is a no-op and the release is exactly the
unsigned build from before. If only some secrets of a mode exist, the run **fails** with a message
instead of quietly shipping unsigned files.

### Secrets (Settings > Secrets and variables > Actions)

| Mode | Repository secrets |
|---|---|
| `artifact` (Azure Artifact Signing) | `ARTIFACT_SIGNING_ENDPOINT` (e.g. `https://eus.codesigning.azure.net`, your account's region)<br>`ARTIFACT_SIGNING_ACCOUNT` (the Artifact Signing account name)<br>`ARTIFACT_SIGNING_PROFILE` (the certificate profile name)<br>`AZURE_TENANT_ID`, `AZURE_CLIENT_ID`, `AZURE_CLIENT_SECRET` (an app registration / service principal with the **Artifact Signing Certificate Profile Signer** role on the account) |
| `keyvault` (OV/EV key in Azure Key Vault) | `AZURE_KEY_VAULT_URL` (e.g. `https://cast-signing.vault.azure.net`)<br>`AZURE_KEY_VAULT_CERTIFICATE` (the certificate's name in the vault)<br>`AZURE_TENANT_ID`, `AZURE_CLIENT_ID`, `AZURE_CLIENT_SECRET` (a service principal allowed to get the certificate and sign with the key) |
| `pfx` (testing, or an old OV .pfx) | `WINDOWS_PFX_BASE64` (the .pfx, base64: `[Convert]::ToBase64String([IO.File]::ReadAllBytes('cert.pfx'))`)<br>`WINDOWS_PFX_PASSWORD` |

Optional repository **variables** (not secrets):
- `SIGN_TIMESTAMP_URL`: overrides the timestamp server. The defaults are
  `http://timestamp.acs.microsoft.com` for `artifact` and `http://timestamp.digicert.com` for the
  others.
- `ARTIFACT_SIGNING_CLIENT_VERSION`: pins the `Microsoft.ArtifactSigning.Client` NuGet package
  that provides SignTool's plug-in (default: latest).

**Tools used:**
- `artifact` and `pfx`: the runner's Windows SDK `signtool.exe`. `artifact` adds the
  `Azure.CodeSigning.Dlib.dll` plug-in and a `metadata.json`.
- `keyvault`: [AzureSignTool](https://github.com/vcsjones/AzureSignTool) 7.0.1, installed with
  `dotnet tool install`.

Secrets reach only the three signing steps, never third-party actions.

## Step by step: from purchase to the first signed release

**Path A, Azure Artifact Signing** (US/Canada individual, or an organization in a listed country):
1. Create an Azure account and a subscription with a payment method.
2. In the Azure portal, create an **Artifact Signing account** (Basic tier). Note its **endpoint**
   (region URL) and **name**.
3. Create an **identity validation** request (Public Trust; individual or organization) and
   complete Microsoft's verification. This takes days; organizations may need business documents.
4. Once validated, create a **certificate profile** (Public Trust). Note its name.
5. In Microsoft Entra ID, create an **app registration** with a **client secret**. Give it the
   **Artifact Signing Certificate Profile Signer** role on the signing account.
6. Add the six `artifact` secrets above to the repository.
7. Do a test run: Actions > **release** > Run workflow (or push a `v*` tag). In the **Build
   installer** log, "Signatures" should say `Valid` for all three files. Download the draft, check
   the files' Properties > Digital Signatures, then delete the draft.
8. Release as usual (RELEASING.md). Expect SmartScreen warnings until downloads build reputation.

**Path B, an OV or EV certificate in Azure Key Vault:**
1. Create an Azure **Key Vault**: the **Premium** tier, or a Managed HSM, so the key is
   hardware-backed as the CA/B rules require.
2. Buy the certificate from a CA that supports Key Vault (Microsoft's EV list for drivers:
   Certum, DigiCert, GlobalSign, IdenTrust, Sectigo, SSL.com). Choose "install on my own HSM /
   Azure Key Vault":
   - Generate the key and CSR inside Key Vault (Certificates > Generate, non-exportable,
     RSA-HSM 3072 or 4096).
   - Send the CSR plus the CA's required **key attestation** (SSL.com lists $75 for this).
   - Complete validation: organization documents, a callback, and a D-U-N-S number for most
     organizations. Allow 3–5 days or longer (DRIVER.md).
3. Merge the issued certificate into Key Vault.
4. Create a service principal with permission to read the certificate and sign with its key (Key
   Vault Crypto User + Certificate User roles, or the equivalent access policy).
5. Add the five `keyvault` secrets, run a test as in Path A step 7, then release.
6. For the driver later: upload the same EV certificate's public part in Partner Center to
   register for the Hardware Program (DRIVER.md step list).

**Path C, pfx, to test the pipeline only:**
1. Make a self-signed certificate:
   ```powershell
   $c = New-SelfSignedCertificate -Type CodeSigningCert -Subject "CN=Cast Test" -CertStoreLocation Cert:\CurrentUser\My
   ```
2. Export it:
   ```powershell
   Export-PfxCertificate -Cert $c -FilePath cast-test.pfx -Password (Read-Host -AsSecureString)
   ```
3. Add `WINDOWS_PFX_BASE64` and `WINDOWS_PFX_PASSWORD`, then do a test run. The signatures show
   `UnknownError` / not trusted on other PCs, which is expected for a self-signed certificate.
4. Delete the two secrets again afterwards.

## Not verified yet

- No run has signed anything. Only the unsigned path is proven (see the PR). Each mode's
  first real run should be checked as in step 7.
- Exactly which files Tauri passes to `signCommand` (for example, whether it signs the NSIS
  uninstaller inside the installer) isn't documented. The first signed run's log shows every
  `sign:` line.

## Sources

- Microsoft, code signing options for Windows apps (updated 2026-11-10): https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/code-signing-options
- Microsoft, SmartScreen reputation for app developers (updated 2026-08-17): https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation
- Azure Artifact Signing overview: https://learn.microsoft.com/en-us/azure/artifact-signing/overview
- Azure Artifact Signing quickstart (eligibility; updated 2026-11-20): https://learn.microsoft.com/en-us/azure/artifact-signing/quickstart
- Azure Artifact Signing FAQ (not EV): https://learn.microsoft.com/en-us/azure/artifact-signing/faq
- Azure Artifact Signing, SignTool integration (`Microsoft.ArtifactSigning.Client`, metadata.json, timestamp): https://learn.microsoft.com/en-us/azure/artifact-signing/how-to-signing-integrations
- Azure Artifact Signing pricing: https://azure.microsoft.com/en-us/pricing/details/artifact-signing/
- Tauri 2, Windows code signing (`signCommand`; updated 2026-10-27): https://v2.tauri.app/distribute/sign/windows/
- AzureSignTool: https://github.com/vcsjones/AzureSignTool
- Driver signing, EV requirement and CA list: https://learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/code-signing-reqs (see [DRIVER.md](DRIVER.md) for the rest)
- SSL.com EV prices, Key Vault attestation fee: https://www.ssl.com/products/software-integrity/code-signing/ev/
- Certum code signing: https://shop.certum.eu/code-signing.html
