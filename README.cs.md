# Immich Expander pro počítače

[English](README.md) · **Čeština** · [Aplikace pro počítače](https://github.com/Jirkas-prog/Jirkas-prog/blob/main/desktop.cs.md) · [Autor](https://github.com/Jirkas-prog)

Videa z Immichu může převádět počítač s Windows, Linuxem nebo macOS. V Home Assistantu nainstalujte [doplněk Immich Expander](https://github.com/Jirkas-prog/home-assistant-addons/tree/main/video_tunnel). Na každý počítač, který má pomáhat, nainstalujte odpovídajícího klienta.

## Stažení

<table><tr><td width="33%" align="center"><a href="#windows"><img src="store/immich-windows/preview.jpg" alt="Nastavení klienta pro Windows" width="100%"><br><b>Windows</b></a></td>
<td width="33%" align="center"><a href="#linux"><img src="store/immich-linux/preview.jpg" alt="Stav převodu v terminálu Linuxu" width="100%"><br><b>Linux</b></a></td>
<td width="33%" align="center"><a href="#macos"><img src="store/immich-macos/preview.jpg" alt="Stav převodu v terminálu macOS" width="100%"><br><b>macOS</b></a></td></tr></table>

*Kliknutím na systém přejdete k návodu. [Snímky obrazovky obsahují ukázková data.](docs/previews.md)*

| Systém | Kódování | Stažení 0.10.0 |
| --- | --- | --- |
| Windows 10 nebo 11 x64 | NVIDIA NVENC, Intel Quick Sync, AMD AMF nebo procesor | [Instalátor EXE](https://github.com/Jirkas-prog/immich-expander-clients/releases/download/immich-expander-desktop-v0.10.0/Immich-Expander-0.10.0-Windows-x64-Setup.exe) · [ZIP](https://github.com/Jirkas-prog/immich-expander-clients/releases/download/immich-expander-desktop-v0.10.0/Immich-Expander-0.10.0-Windows-x64.zip) |
| Linux x86-64 nebo ARM64 se systemd | NVIDIA NVENC, VA-API nebo procesor | [ZIP pro Linux](https://github.com/Jirkas-prog/immich-expander-clients/releases/download/immich-expander-desktop-v0.10.0/Immich-Expander-0.10.0-Linux.zip) |
| macOS na Intelu nebo Apple Silicon | Procesor s libx264 | [ZIP pro macOS](https://github.com/Jirkas-prog/immich-expander-clients/releases/download/immich-expander-desktop-v0.10.0/Immich-Expander-0.10.0-macOS.zip) |

[Kontrolní součty SHA-256](https://github.com/Jirkas-prog/immich-expander-clients/releases/download/immich-expander-desktop-v0.10.0/SHA256SUMS) · [Vydání 0.10.0](https://github.com/Jirkas-prog/immich-expander-clients/releases/tag/immich-expander-desktop-v0.10.0) · [Všechna vydání](https://github.com/Jirkas-prog/immich-expander-clients/releases)

## Instalace a výběr jazyka

Porovnejte kontrolní součet staženého souboru se seznamem `SHA256SUMS`. Archiv ZIP rozbalte do nové složky. Pro Linux a macOS potřebujete Python 3.10 nebo novější. Od verze 0.10.1 se terminálový klient řídí jazykem prostředí, dokud si neuložíte volbu pomocí `--lang cs` nebo `--lang en`.

### Windows

Spusťte instalátor pod účtem, který bude videa převádět. Vyberte češtinu nebo angličtinu a projděte kontrolou hardwaru a sítě. Jazyk později změníte v **Nastavení → Obecné**. Archiv ZIP obsahuje instalační skript pro PowerShell. [Podrobný návod pro Windows v angličtině](windows/README.md)

### Linux

V rozbalené složce spusťte `python3 install.py --guide` pro nápovědu a potom `sudo python3 install.py --lang cs` pro instalaci. Zadejte místní adresu IPv4 Home Assistantu. Služba se spustí automaticky. Stav ověříte příkazem `sudo immich-expander status`. Příkaz `sudo immich-expander help --lang en` přepne klienta do angličtiny. [Podrobný návod pro Linux v angličtině](linux/README.md)

### macOS

V rozbalené složce spusťte pod běžným účtem `python3 expander_macos.py setup --lang cs`. Potom spusťte `python3 expander_macos.py serve` a nechte terminál otevřený. Ve druhém okně zobrazíte stav příkazem `python3 expander_macos.py status`. Do angličtiny přepnete příkazem `python3 expander_macos.py help --lang en`. [Podrobný návod pro macOS v angličtině](macos/README.md)

## Párování a první video

1. Zkopírujte soukromý párovací kód z průvodce na počítači. Každý počítač má vlastní kód.
2. V Home Assistantu otevřete **Immich Expander → Offloading → Zařízení a párování**. Zvolte párování počítače, vyplňte název a vložte kód.
3. Ověřte spojení a zkuste zkušební video. V části **Offloading → Pravidla kódování** zapojte počítač a uložte jeho prioritu.

Když je počítač připojený a nic nedělá, ověřte pozastavení na obou stranách, limit počítače a frontu v Immichu. Ve Windows otevřete **Nápovědu**, v terminálu použijte příkaz `help`. Nápověda funguje i bez připojení.

## Aktualizace, návrat a odebrání

Pozastavte příjem nových úloh a počkejte, až přenosy doběhnou. Uschovejte předchozí ověřený balíček a bezpečně zálohujte nastavení i párovací údaje. Ve Windows ukončete klienta přes ikonu u hodin a spusťte instalátor pod stejným účtem. V Linuxu znovu spusťte instalátor a obnovte práci příkazem `sudo immich-expander resume`. Na Macu zastavte klienta pomocí Control+C a spusťte `serve` z nové složky. Zkontrolujte spojení a otestujte převod.

Pro návrat použijte stejný postup s původním balíčkem. Při trvalém odebrání nejprve počítač vyřaďte z pravidel a zrušte párování. Ve Windows vypněte automatické spouštění, ukončete klienta a odeberte zástupce i instalační složku. V Linuxu zastavte službu příkazem `sudo systemctl disable --now immich-expander.service`. Na Macu po zastavení odeberte rozbalenou složku. Soukromá nastavení odstraňte jen tehdy, když už nebudete obnovovat párování. Umístění najdete v návodech pro jednotlivé systémy.

## Síť a podmínky používání

Převádějte pouze média, k jejichž zpracování máte oprávnění. Spárované počítače dostávají vstupní data videa a mohou vidět názvy a cesty souborů. Párovací kód uchovávejte v soukromí. Port kodéru povolte pouze pro Home Assistant v důvěryhodné síti. Nevystavujte ho do internetu.

Kodér používá [ffmpeg-over-ip 7.0.0](https://github.com/steelbrain/ffmpeg-over-ip/releases/tag/v7.0.0) a FFmpeg. Zachovejte přiložené licenční informace těchto součástí. Repozitář neuděluje samostatnou otevřenou licenci ke kódu klientů.

[Přehled změn](CHANGELOG.md) · [Sestavení a testy](README.md#development) · [Katalog projektů](https://github.com/Jirkas-prog/Jirkas-prog/blob/main/catalog.cs.md)
