# Changelog

## 0.11.0

- Paired Windows, Linux and macOS computers can now process smart search, face detection and OCR with Immich Expander 0.21.0. AI offloading starts disabled. Existing video settings and pairing are preserved.
- Select tasks in **AI offloading** on Windows or with the `ai` command on Linux and macOS. Each computer has a shared AI limit independent of video encoding.
- The client forwards authenticated, encrypted AI requests to a separately installed Immich Machine Learning service on the same computer. Follow the [setup and rollback guide](README.md#optional-ai-offloading) before enabling this feature.

## 0.10.1

- Choose Czech or English on Linux and macOS with `--lang cs` or `--lang en`. Setup, help, status and error messages use the selected language. Command names, pairing data and machine-readable JSON stay compatible.
- Windows now explains what to check when preferences cannot be saved or sign-in startup cannot be changed.
- Existing installations keep their pairing. Finish active encodes before updating. See the [installation and update guide](README.md) for your platform.

## 0.10.0

- The Windows installer and three platform archives are available in the [first release from this repository](https://github.com/Jirkas-prog/immich-expander-clients/releases/tag/immich-expander-desktop-v0.10.0).
