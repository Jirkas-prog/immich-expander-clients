using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Management;
using System.Net;
using System.Net.NetworkInformation;
using System.Net.Sockets;
using System.Security.Cryptography;
using System.Text;
using System.Threading;
using System.Windows.Forms;
using Microsoft.Win32;

namespace VideoTunnel {
    sealed class Lan {
        public string Id, Address, Name;
        public override string ToString() { return Name + "   " + Address; }
        static bool Private(IPAddress ip) {
            var b=ip.GetAddressBytes();
            return b.Length==4 && (b[0]==10 || (b[0]==192 && b[1]==168) || (b[0]==172 && b[1]>=16 && b[1]<=31));
        }
        public static List<Lan> Connected() {
            var result=new List<Lan>();
            var adapters=NetworkInterface.GetAllNetworkInterfaces();
            using(var query=new ManagementObjectSearcher(@"root\StandardCimv2","SELECT InstanceID, Name, InterfaceIndex FROM MSFT_NetConnectionProfile"))
            using(var profiles=query.Get()) foreach(ManagementObject profile in profiles) using(profile) {
                int index=Convert.ToInt32(profile["InterfaceIndex"]);
                var nic=adapters.FirstOrDefault(n=>n.OperationalStatus==OperationalStatus.Up && n.Supports(NetworkInterfaceComponent.IPv4)
                    && n.GetIPProperties().GetIPv4Properties().Index==index);
                if(nic==null) continue;
                string id=Convert.ToString(profile["InstanceID"]);
                if(String.IsNullOrWhiteSpace(id))continue;
                foreach(var addr in nic.GetIPProperties().UnicastAddresses.Where(a=>Private(a.Address))) {
                    result.Add(new Lan {Id=id, Name=Convert.ToString(profile["Name"]), Address=addr.Address.ToString()});
                }
            }
            return result;
        }
    }

    sealed class Window : Form {
        const int Port=5050;
        readonly string dir=AppDomain.CurrentDomain.BaseDirectory;
        readonly RegistryKey settings=Registry.CurrentUser.CreateSubKey(@"Software\VideoTunnel");
        readonly ComboBox networks=new ComboBox {DropDownStyle=ComboBoxStyle.DropDownList,Width=425};
        readonly CheckBox home=new CheckBox {Text="Pouze na vybrané domácí síti",AutoSize=true};
        readonly CheckBox enabled=new CheckBox {Text="Povolit kódování",AutoSize=true};
        readonly Label status=new Label {AutoSize=true,MaximumSize=new Size(500,0)};
        readonly Button copy=new Button {Text="Kopírovat párovací údaj",AutoSize=true};
        readonly NotifyIcon icon=new NotifyIcon();
        readonly System.Windows.Forms.Timer timer=new System.Windows.Forms.Timer {Interval=3000};
        string chosen, bound, secret;
        bool rebuilding, quitting, startHidden;
        Process child;
        DateTime retry;
        static Label Title(string s,float size) {return new Label {Text=s,AutoSize=true,Font=new Font("Segoe UI",size,FontStyle.Bold),Margin=new Padding(3,14,3,7)};}
        public Window(bool startInTray, EventWaitHandle openWindow) {
            startHidden=startInTray;
            Text="Video Tunnel"; Width=570; Height=455; MinimumSize=new Size(500,410);
            Font=new Font("Segoe UI",10); BackColor=Color.FromArgb(22,26,32); ForeColor=Color.FromArgb(232,239,250);
            var stack=new FlowLayoutPanel {Dock=DockStyle.Fill,Padding=new Padding(24,7,24,16),FlowDirection=FlowDirection.TopDown,WrapContents=false,AutoScroll=true};
            Controls.Add(stack);
            stack.Controls.Add(Title("Video Tunnel",23)); stack.Controls.Add(status);stack.Controls.Add(Title("Domácí síť",12));stack.Controls.Add(networks);
            stack.Controls.Add(home); stack.Controls.Add(enabled);stack.Controls.Add(Title("Propojení s Home Assistantem",12));
            copy.FlatStyle=FlatStyle.Flat; copy.BackColor=Color.FromArgb(175,203,248); copy.ForeColor=Color.FromArgb(18,35,55);
            stack.Controls.Add(copy);
            var instructions=new Label {Text="V doplňku Video Tunnel otevři Připojení a vlož zkopírovaný údaj.",MaximumSize=new Size(470,0),AutoSize=true};
            stack.Controls.Add(instructions);
            chosen=(string)settings.GetValue("Network","");
            home.Checked=(int)settings.GetValue("HomeOnly",1)==1; enabled.Checked=(int)settings.GetValue("Enabled",1)==1;
            var saved=settings.GetValue("Pairing") as byte[];
            if(saved==null) {
                var bytes=new byte[32]; using(var rng=RandomNumberGenerator.Create())rng.GetBytes(bytes);
                secret=Convert.ToBase64String(bytes); settings.SetValue("Pairing",ProtectedData.Protect(bytes,null,DataProtectionScope.CurrentUser));
            } else secret=Convert.ToBase64String(ProtectedData.Unprotect(saved,null,DataProtectionScope.CurrentUser));
            networks.SelectedIndexChanged+=(s,e)=>{if(!rebuilding && networks.SelectedItem!=null){chosen=((Lan)networks.SelectedItem).Id; settings.SetValue("Network",chosen); RefreshEncoder();}};
            home.CheckedChanged+=(s,e)=>{settings.SetValue("HomeOnly",home.Checked?1:0);RefreshEncoder();};
            enabled.CheckedChanged+=(s,e)=>{settings.SetValue("Enabled",enabled.Checked?1:0);retry=DateTime.MinValue;RefreshEncoder();};
            copy.Click+=(s,e)=>{if(bound!=null){string code=Convert.ToBase64String(Encoding.ASCII.GetBytes(bound+":"+Port+"|"+secret)); Clipboard.SetText("VT1."+code);}};
            var menu=new ContextMenuStrip(); menu.Items.Add("Otevřít",null,(s,e)=>OpenWindow());
            menu.Items.Add("Povolit / vypnout kódování",null,(s,e)=>enabled.Checked=!enabled.Checked);
            menu.Items.Add("Ukončit",null,(s,e)=>{quitting=true;Close();});
            icon.Icon=SystemIcons.Application;icon.Text="Video Tunnel";icon.ContextMenuStrip=menu;icon.Visible=true;
            icon.DoubleClick+=(s,e)=>OpenWindow();
            FormClosing+=(s,e)=>{if(!quitting && e.CloseReason==CloseReason.UserClosing){e.Cancel=true;Hide();}else{timer.Stop();StopEncoder();icon.Dispose();settings.Dispose();}};
            timer.Tick+=(s,e)=>{if(openWindow.WaitOne(0))OpenWindow(); RefreshEncoder();}; RefreshEncoder();timer.Start();
        }
        protected override void SetVisibleCore(bool value) {
            if(value && startHidden) {
                startHidden=false;
                if(!IsHandleCreated) CreateHandle();
                value=false;
            }
            base.SetVisibleCore(value);
        }
        void OpenWindow() { Show();WindowState=FormWindowState.Normal;Activate(); }
        void StopEncoder() {
            bound=null;
            Job.Stop();
            if(child!=null){try{if(!child.HasExited){child.Kill();child.WaitForExit(2000);}}catch(InvalidOperationException){} child.Dispose();child=null;}
        }
        static bool Listening(string ip,int port) {
            return IPGlobalProperties.GetIPGlobalProperties().GetActiveTcpListeners().Any(e=>e.Address.ToString()==ip && e.Port==port);
        }
        void RefreshEncoder() {
            try {
                var current=Lan.Connected();
                rebuilding=true;
                string old=String.Join("|",networks.Items.Cast<Lan>().Select(n=>n.Id+n.Address));
                string fresh=String.Join("|",current.Select(n=>n.Id+n.Address));
                if(old!=fresh) {
                    networks.Items.Clear(); foreach(var item in current)networks.Items.Add(item);
                    var match=current.FirstOrDefault(n=>n.Id==chosen);
                    if(match!=null)networks.SelectedItem=match;
                }
                rebuilding=false;
                var lan=current.FirstOrDefault(n=>n.Id==chosen);
                if(lan==null && !home.Checked)lan=current.FirstOrDefault();
                string desired=enabled.Checked && lan!=null ? lan.Address:null;
                if(child!=null && child.HasExited) {StopEncoder();retry=DateTime.UtcNow.AddSeconds(15);}
                if(desired!=bound) {
                    StopEncoder();
                    if(desired!=null && DateTime.UtcNow>=retry) {
                        if(Listening(desired,Port))throw new IOException("Port 5050 už používá jiná aplikace.");
                        var start=new ProcessStartInfo(Path.Combine(dir,"ffmpeg-over-ip-server.exe"));
                        start.UseShellExecute=false;start.CreateNoWindow=true;start.WorkingDirectory=dir;
                        start.EnvironmentVariables.Remove("FFMPEG_OVER_IP_SERVER_CONFIG");
                        start.EnvironmentVariables["FFMPEG_OVER_IP_SERVER_ADDRESS"]=desired+":"+Port;
                        start.EnvironmentVariables["FFMPEG_OVER_IP_SERVER_AUTH_SECRET"]=secret;
                        child=Process.Start(start); Job.Attach(child);bound=desired;
                    }
                }
                bool live=bound!=null && child!=null && !child.HasExited && Listening(bound,Port);
                copy.Enabled=live;
                status.Text=live ? "Připraveno pro Home Assistant   ·   "+bound+":"+Port : !enabled.Checked ? "Kódování vypnuto" :
                    current.Count==0 ? "Čeká na síť s privátní adresou IPv4" :
                    lan==null ? "Čeká na výběr nebo připojení domácí sítě" : "Čeká na spuštění kodéru";
            } catch(Exception error) { rebuilding=false;StopEncoder();copy.Enabled=false;status.Text=error.GetBaseException().Message;}
        }
    }
    static class Job {
        // Closing the handle also terminates any ffmpeg children after tray exit or crash.
        [System.Runtime.InteropServices.DllImport("kernel32.dll")] static extern IntPtr CreateJobObject(IntPtr a,string n);
        [System.Runtime.InteropServices.DllImport("kernel32.dll")] static extern bool SetInformationJobObject(IntPtr h,int cls,IntPtr data,uint size);
        [System.Runtime.InteropServices.DllImport("kernel32.dll")] static extern bool AssignProcessToJobObject(IntPtr h,IntPtr p);
        [System.Runtime.InteropServices.DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
        static IntPtr handle;
        public static void Attach(Process p) {
            if(handle!=IntPtr.Zero){CloseHandle(handle);handle=IntPtr.Zero;}
            handle=CreateJobObject(IntPtr.Zero,null);
            int size=IntPtr.Size==8?144:112;
            IntPtr mem=System.Runtime.InteropServices.Marshal.AllocHGlobal(size);
            try {
                System.Runtime.InteropServices.Marshal.Copy(new byte[size],0,mem,size);
                System.Runtime.InteropServices.Marshal.WriteInt32(mem,16,0x2000);
                if(handle==IntPtr.Zero || !SetInformationJobObject(handle,9,mem,(uint)size) || !AssignProcessToJobObject(handle,p.Handle))
                    throw new InvalidOperationException("Windows nepovolil správu procesu kodéru.");
            } finally {System.Runtime.InteropServices.Marshal.FreeHGlobal(mem);}
        }
        public static void Stop(){if(handle!=IntPtr.Zero){CloseHandle(handle);handle=IntPtr.Zero;}}
    }
    static class Program {
        [STAThread] static void Main(string[] args) {
            bool tray=args.Any(a=>String.Equals(a,"--tray",StringComparison.OrdinalIgnoreCase));
            bool first;
            using(var openWindow=new EventWaitHandle(false,EventResetMode.AutoReset,@"Local\VideoTunnelShowWindow"))
            using(var mutex=new Mutex(true,@"Local\VideoTunnelTray",out first)) {
                if(!first){if(!tray)openWindow.Set();return;}
                Application.EnableVisualStyles();Application.Run(new Window(tray,openWindow));
            }
        }
    }
}
