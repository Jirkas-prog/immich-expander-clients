using System;
using System.Diagnostics;
using System.Drawing;
using System.Globalization;
using System.IO;
using System.IO.Compression;
using System.Reflection;
using System.Security.Cryptography;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;
using Microsoft.Win32;

internal sealed class Setup : Form
{
    const string Product = "Immich Expander";
    const string RunKey = @"Software\Microsoft\Windows\CurrentVersion\Run";
    static readonly string Destination = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Programs", "VideoTunnel");
    static readonly string Client = Path.Combine(Destination, "VideoTunnel.exe");
    static readonly string Shortcut = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Programs), Product + ".lnk");
    static string T(string english, string czech)
    {
        return CultureInfo.CurrentUICulture.TwoLetterISOLanguageName == "cs" ? czech : english;
    }

    [STAThread]
    static int Main(string[] args)
    {
        if (args.Length != 0)
        {
            if (args.Length != 1 || args[0] != "--verify-only") return 2;
            try { Unpack(true); return 0; }
            catch { return 1; }
        }
        bool first;
        using (var mutex = new Mutex(true, @"Local\ImmichExpanderDesktopSetup", out first))
        {
            if (!first) return 2;
            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            Application.Run(new Setup());
        }
        return 0;
    }

    static void Check(string file, string expected)
    {
        using (var input = File.OpenRead(file))
        using (var sha = SHA256.Create())
        {
            var actual = BitConverter.ToString(sha.ComputeHash(input)).Replace("-", "");
            if (!String.Equals(expected, actual, StringComparison.OrdinalIgnoreCase))
                throw new InvalidDataException(T("Package verification failed.", "Ověření instalačního balíčku selhalo."));
        }
    }

    static void Unpack(bool verifyOnly)
    {
        string work = Path.Combine(Path.GetTempPath(), "Expander-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(work);
        try
        {
            string zip = Path.Combine(work, "Payload.zip");
            using (var payload = Assembly.GetExecutingAssembly().GetManifestResourceStream("Payload.zip"))
            using (var output = File.Create(zip)) payload.CopyTo(output);
            Check(zip, PackageInfo.Archive);
            ZipFile.ExtractToDirectory(zip, work);
            string encoder = Path.Combine(work, "encoder-v7.zip");
            Check(encoder, PackageInfo.Encoder);
            Check(Path.Combine(work, "VideoTunnel.exe"), PackageInfo.Client);
            using (var archive = ZipFile.OpenRead(encoder))
            {
                foreach (string name in new[] {"ffmpeg.exe", "ffprobe.exe", "ffmpeg-over-ip-server.exe", "LICENSE", "LICENSE.ffmpeg"})
                    if (archive.GetEntry(name) == null) throw new InvalidDataException(name);
            }
            if (verifyOnly) return;
            if (Directory.Exists(Destination) || File.Exists(Shortcut)) Update(work);
            else FirstInstall(work, encoder);
        }
        finally { Clean(work); }
    }

    static void Clean(string temporary)
    {
        try { Directory.Delete(temporary, true); }
        catch (IOException) { }
        catch (UnauthorizedAccessException) { }
    }

    static void FirstInstall(string work, string encoder)
    {
        // Keep staging on the target volume. Directory.Move fails if another installer wins.
        string stage = Destination + "-" + Guid.NewGuid().ToString("N");
        Directory.CreateDirectory(stage);
        bool moved = false;
        try
        {
            ZipFile.ExtractToDirectory(encoder, stage);
            File.Move(Path.Combine(stage, "ffmpeg.exe"), Path.Combine(stage, "ffmpeg-real.exe"));
            foreach (string name in new[] {"VideoTunnel.exe", "ffmpeg.exe"})
                File.Copy(Path.Combine(work, "VideoTunnel.exe"), Path.Combine(stage, name));
            Directory.Move(stage, Destination);
            moved = true;
            string linkPath = Path.Combine(work, Product + ".lnk");
            dynamic shell = Activator.CreateInstance(Type.GetTypeFromProgID("WScript.Shell", true));
            dynamic link = shell.CreateShortcut(linkPath);
            link.TargetPath = Client;
            link.WorkingDirectory = Destination;
            link.Save();
            Directory.CreateDirectory(Path.GetDirectoryName(Shortcut));
            File.Copy(linkPath, Shortcut);
            try
            {
                using (var key = Registry.CurrentUser.CreateSubKey(RunKey))
                    key.SetValue(Product, "\"" + Client + "\" --tray");
            }
            catch (Exception error)
            {
                File.Delete(Shortcut);
                throw new IOException(T(
                    "Windows could not enable startup at sign-in. Check your account permissions and try again.",
                    "Windows nemohl povolit automatické spouštění po přihlášení. Zkontrolujte oprávnění svého účtu a zkuste to znovu."), error);
            }
        }
        catch
        {
            if (moved) Directory.Move(Destination, stage);
            throw;
        }
        finally { if (Directory.Exists(stage)) Clean(stage); }
    }

    static void Update(string work)
    {
        var start = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, @"WindowsPowerShell\v1.0\powershell.exe"));
        start.Arguments = "-NoLogo -NoProfile -NonInteractive -File \"" + Path.Combine(work, "install.ps1") + "\" -NoLaunch";
        start.UseShellExecute = false;
        start.CreateNoWindow = true;
        start.RedirectStandardError = true;
        start.WorkingDirectory = work;
        using (var process = Process.Start(start))
        {
            string error = process.StandardError.ReadToEnd();
            process.WaitForExit();
            if (process.ExitCode == 0) return;
            if (error.Contains("An encoder connection is active"))
                throw new IOException(T("Finish active videos and quit the encoder from the tray, then retry.",
                    "Dokončete převody a ukončete kodér v oznamovací oblasti. Poté aktualizaci zopakujte."));
            throw new IOException(T(
                "Update failed. Check that the encoder has stopped and your account can run the installer. Exit code ",
                "Aktualizace se nezdařila. Ověřte, že je kodér vypnutý a váš účet může spustit instalátor. Kód chyby ") + process.ExitCode);
        }
    }

    readonly Button install = new Button();
    readonly Button cancel = new Button();
    readonly ProgressBar progress = new ProgressBar();
    readonly Label message = new Label();
    bool busy;

    Setup()
    {
        bool updating = File.Exists(Client);
        Text = Product + " · " + T("Setup", "Instalace");
        Icon = Icon.ExtractAssociatedIcon(Application.ExecutablePath);
        StartPosition = FormStartPosition.CenterScreen;
        FormBorderStyle = FormBorderStyle.FixedDialog;
        MaximizeBox = false;
        AutoScaleMode = AutoScaleMode.Dpi;
        ClientSize = new Size(520, 269);
        BackColor = Color.FromArgb(21, 24, 30);
        ForeColor = Color.WhiteSmoke;
        Font = new Font("Segoe UI", 10);
        Controls.Add(new Label { Text = Product + "  " + PackageInfo.Version, Font = new Font(Font.FontFamily, 18, FontStyle.Bold),
            Bounds = new Rectangle(24, 17, 470, 43), ForeColor = Color.FromArgb(173, 205, 255) });
        message.Bounds = new Rectangle(26, 70, 466, 77);
        message.Text = updating
            ? T("Update this Windows account. Your pairing and startup choice will be preserved.", "Aktualizace zachová párování i volbu automatického spuštění.")
            : T("Install for this Windows account and start at sign-in. Choose your language when the app opens. You can change startup in App settings.",
                "Aplikace se nainstaluje pro váš účet a bude se spouštět po přihlášení. Při prvním otevření zvolíte jazyk. Spouštění můžete změnit v nastavení aplikace.");
        Controls.Add(message);
        Controls.Add(new Label { Text = Destination, AutoEllipsis = true, Bounds = new Rectangle(26, 147, 465, 28), ForeColor = Color.Silver });
        progress.Bounds = new Rectangle(26, 180, 465, 6);
        progress.Style = ProgressBarStyle.Marquee;
        progress.Visible = false;
        Controls.Add(progress);
        cancel.Text = T("Cancel", "Zrušit");
        cancel.Bounds = new Rectangle(235, 206, 112, 39);
        cancel.DialogResult = DialogResult.Cancel;
        cancel.FlatStyle = FlatStyle.Flat;
        CancelButton = cancel;
        Controls.Add(cancel);
        install.Text = updating ? T("Update", "Aktualizovat") : T("Install", "Nainstalovat");
        install.Bounds = new Rectangle(360, 206, 131, 39);
        install.FlatStyle = FlatStyle.Flat;
        install.BackColor = Color.FromArgb(173, 205, 255);
        install.ForeColor = BackColor;
        install.Click += Install;
        AcceptButton = install;
        Controls.Add(install);
        FormClosing += (sender, e) => { if (busy) e.Cancel = true; };
    }

    async void Install(object sender, EventArgs e)
    {
        if (busy) return;
        busy = progress.Visible = true;
        install.Enabled = cancel.Enabled = false;
        message.Text = T("Verifying and installing the encoder…", "Ověřuji a instaluji kodér…");
        try
        {
            await Task.Run(() => Unpack(false));
            Process.Start(new ProcessStartInfo(Client) { WorkingDirectory = Destination, UseShellExecute = false });
        }
        catch (Exception error)
        {
            message.Text = T("Setup could not finish.", "Instalaci se nepodařilo dokončit.");
            MessageBox.Show(this, error.Message, Text, MessageBoxButtons.OK, MessageBoxIcon.Error);
            return;
        }
        finally
        {
            busy = progress.Visible = false;
            install.Enabled = cancel.Enabled = true;
        }
        Close();
    }
}
