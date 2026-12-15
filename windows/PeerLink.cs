using System;
using System.Collections.Generic;
using System.Linq;
using System.Net;
using System.Net.NetworkInformation;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Threading.Tasks;

namespace VideoTunnel {
    static class HomeNetwork {
        [DllImport("iphlpapi.dll", ExactSpelling=true)]
        static extern int SendARP(uint dest, uint src, byte[] mac, ref uint length);

        public static string NormalizeMac(string mac) {
            var clean=(mac??"").Replace(":","").Replace("-","").Trim().ToUpperInvariant();
            return clean.Length==12 && clean.All(Uri.IsHexDigit) ? clean : "";
        }

        public static bool IsHomeGateway(string expected) {
            if (NormalizeMac(expected)=="") return false;
            foreach (var nic in NetworkInterface.GetAllNetworkInterfaces()) {
                if (nic.OperationalStatus!=OperationalStatus.Up ||
                    (nic.NetworkInterfaceType!=NetworkInterfaceType.Ethernet && nic.NetworkInterfaceType!=NetworkInterfaceType.Wireless80211)) continue;
                var props=nic.GetIPProperties();
                foreach(var local in props.UnicastAddresses.Where(a=>Lan.Private(a.Address))) {
                    var src=BitConverter.ToUInt32(local.Address.GetAddressBytes(),0);
                    var mask=BitConverter.ToUInt32(local.IPv4Mask.GetAddressBytes(),0);
                    foreach(var gate in props.GatewayAddresses.Where(g=>Lan.Private(g.Address))) {
                        var dest=BitConverter.ToUInt32(gate.Address.GetAddressBytes(),0);
                        if((dest & mask)!=(src & mask))continue;
                        byte[] mac=new byte[6];uint length=6;
                        if(SendARP(dest,src,mac,ref length)==0 && length==6 &&
                           NormalizeMac(BitConverter.ToString(mac))==NormalizeMac(expected)) return true;
                    }
                }
            }
            return false;
        }

        public static bool IsTailnet(IPAddress ip) {
            if(ip==null)return false;
            var bytes=ip.GetAddressBytes();
            return bytes.Length==4 && bytes[0]==100 && bytes[1]>=64 && bytes[1]<=127;
        }
        public static IPAddress TailAddress() {
            return NetworkInterface.GetAllNetworkInterfaces()
                .Where(n=>n.OperationalStatus==OperationalStatus.Up && (n.Name.Equals("Tailscale",StringComparison.OrdinalIgnoreCase) || n.Description.Equals("Tailscale Tunnel",StringComparison.OrdinalIgnoreCase)))
                .SelectMany(n=>n.GetIPProperties().UnicastAddresses).Select(a=>a.Address).FirstOrDefault(IsTailnet);
        }
    }

    // Keep the encoder on loopback. Only the paired Raspberry can reach it over the tailnet.
    sealed class PeerLink : IDisposable {
        readonly TcpListener listener;
        readonly IPAddress peer;
        readonly int port;
        readonly HashSet<TcpClient> active=new HashSet<TcpClient>();
        bool closed;
        public PeerLink(IPAddress address, int listenPort, IPAddress allowedPeer, int localPort) {
            peer=allowedPeer;port=localPort;
            listener=new TcpListener(address,listenPort);
            listener.Server.ExclusiveAddressUse=true;
            listener.Start(8);
            Task.Run((Func<Task>)Accept);
        }
        async Task Accept() {
            try {
                for(;;) {
                    var incoming=await listener.AcceptTcpClientAsync().ConfigureAwait(false);
                    var backend=new TcpClient(AddressFamily.InterNetwork);
                    lock(active) {
                        if(closed || active.Count>=16 || !((IPEndPoint)incoming.Client.RemoteEndPoint).Address.Equals(peer)) {
                            incoming.Close(); backend.Close(); continue;
                        }
                        active.Add(incoming);active.Add(backend);
                    }
                    Forward(incoming,backend);
                }
            } catch(SocketException) {} catch(ObjectDisposedException) {}
        }
        async void Forward(TcpClient incoming,TcpClient backend) {
            try {
                await backend.ConnectAsync(IPAddress.Loopback,port).ConfigureAwait(false);
                incoming.NoDelay=backend.NoDelay=true;
                var up=Copy(incoming,backend);
                var down=Copy(backend,incoming);
                await Task.WhenAll(up,down).ConfigureAwait(false);
            } catch(System.IO.IOException) {} catch(SocketException) {} catch(InvalidOperationException) {}
            finally {
                lock(active){active.Remove(incoming);active.Remove(backend);}
                incoming.Close();backend.Close();
            }
        }
        static async Task Copy(TcpClient from,TcpClient to) {
            try {
                await from.GetStream().CopyToAsync(to.GetStream()).ConfigureAwait(false);
                var socket=to.Client;
                if(socket!=null)socket.Shutdown(SocketShutdown.Send);
            } catch { from.Close();to.Close();throw; }
        }
        public void Dispose() {
            lock(active){closed=true;listener.Stop();foreach(var socket in active) socket.Close();}
        }
    }
}
