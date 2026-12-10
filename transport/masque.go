// Linux WARP CONNECT-IP transport linked into the RustVPN service.
package main

/*
#include <stdlib.h>
*/
import "C"

import (
    "context"
    "crypto/ecdsa"
    "crypto/elliptic"
    "crypto/rand"
    "crypto/x509"
    "encoding/json"
    "encoding/pem"
    "errors"
    "fmt"
    "math/big"
    "net"
    "net/http"
    "os"
    "sync"
    "time"
    "github.com/Diniboy1123/usque/api"
    "github.com/quic-go/quic-go"
    "github.com/vishvananda/netlink"
    "golang.org/x/sys/unix"
)

const device = "rustvpn0"
const credentials = "/var/lib/rustvpn/masque.json"

type identity struct { Secret []byte; Pin, Endpoint, IPv4, IPv6 string }

func loadIdentity() (identity,error) {
    var id identity
    data, err := os.ReadFile(credentials)
    if err == nil { err = json.Unmarshal(data,&id); return id,err }
    if !errors.Is(err,os.ErrNotExist) { return id,err }
    key,err := ecdsa.GenerateKey(elliptic.P256(),rand.Reader)
    if err != nil { return id,err }
    pub,err := x509.MarshalPKIXPublicKey(&key.PublicKey)
    if err != nil { return id,err }
    client,closeClient:=controlClient(warpAPI)
    previousClient:=http.DefaultClient
    http.DefaultClient=client
    defer func(){http.DefaultClient=previousClient;closeClient()}()
    account,err := api.Register("PC","en_US","",true)
    if err != nil { return id,errors.New("Cloudflare MASQUE registration failed") }
    record,err := api.EnrollKey(account.ID,account.Token,pub,"RustVPN")
    if err != nil || len(record.Config.Peers)==0 { return id,errors.New("Cloudflare MASQUE key enrollment failed") }
    peer := record.Config.Peers[0]
    host,_,err := net.SplitHostPort(peer.Endpoint.V4)
    if err != nil || net.ParseIP(host).To4()==nil { return id,errors.New("invalid MASQUE endpoint") }
    secret,err := x509.MarshalECPrivateKey(key)
    if err != nil { return id,err }
    id=identity{secret,peer.PublicKey,host,record.Config.Interface.Addresses.V4,record.Config.Interface.Addresses.V6}
    f,err:=os.CreateTemp("/var/lib/rustvpn","masque-*")
    if err!=nil {return id,err}; defer os.Remove(f.Name())
    err=json.NewEncoder(f).Encode(id)
    if e:=f.Close();err==nil {err=e}
    if err==nil {err=os.Rename(f.Name(),credentials)}
    return id,err
}

//export rustvpn_masque_endpoint
func rustvpn_masque_endpoint() *C.char {
    id,err:=loadIdentity(); if err!=nil {return C.CString("error: "+err.Error())}
    return C.CString(net.JoinHostPort(id.Endpoint,"443"))
}

func openTun() (*os.File,error) {
    req,err:=unix.NewIfreq(device); if err!=nil{return nil,err}
    req.SetUint16(unix.IFF_TUN | unix.IFF_NO_PI | unix.IFF_TUN_EXCL)
    fd,err:=unix.Open("/dev/net/tun",unix.O_RDWR|unix.O_NONBLOCK|unix.O_CLOEXEC,0)
    if err!=nil{return nil,err}
    if err=unix.IoctlIfreq(fd,unix.TUNSETIFF,req);err!=nil {unix.Close(fd);return nil,err}
    return os.NewFile(uintptr(fd),device),nil
}

func configure(id identity) error {
    link,err:=netlink.LinkByName(device); if err!=nil{return err}
    if err=netlink.LinkSetMTU(link,1280);err!=nil{return err}
    for _,cidr:=range []string{id.IPv4+"/32",id.IPv6+"/128"} {
        addr,err:=netlink.ParseAddr(cidr);if err!=nil{return err}
        if addr.IP.To4()==nil {addr.Flags=unix.IFA_F_NODAD}
        if err=netlink.AddrAdd(link,addr);err!=nil{return err}
    }
    if err=netlink.LinkSetUp(link);err!=nil{return err}
    for _,cidr:=range []string{"0.0.0.0/1","128.0.0.0/1","::/1","8000::/1"} {
        _,dst,_:=net.ParseCIDR(cidr)
        if err=netlink.RouteAdd(&netlink.Route{LinkIndex:link.Attrs().Index,Dst:dst});err!=nil{return err}
    }
    return nil
}

type session struct { close func(); done chan struct{} }
var state struct {sync.Mutex; current *session}

func start(fd C.int) error {
    state.Lock();defer state.Unlock()
    if state.current!=nil{return errors.New("MASQUE is already active")}
    id,err:=loadIdentity();if err!=nil{return err}
    key,err:=x509.ParseECPrivateKey(id.Secret);if err!=nil{return err}
    block,_:=pem.Decode([]byte(id.Pin));if block==nil{return errors.New("invalid Cloudflare key pin")}
    parsed,err:=x509.ParsePKIXPublicKey(block.Bytes);if err!=nil{return err}
    pin,ok:=parsed.(*ecdsa.PublicKey);if !ok{return errors.New("invalid Cloudflare peer key type")}
    now:=time.Now()
    template:=&x509.Certificate{SerialNumber:big.NewInt(now.UnixNano()),NotBefore:now.Add(-time.Minute),NotAfter:now.Add(24*time.Hour)}
    der,err:=x509.CreateCertificate(rand.Reader,template,template,&key.PublicKey,key);if err!=nil{return err}
    tlsConfig,err:=api.PrepareTlsConfig(key,pin,[][]byte{der},"consumer-masque.cloudflareclient.com",false);if err!=nil{return err}
    peer:=net.ParseIP(id.Endpoint).To4()
    if peer==nil{return errors.New("invalid transport address")}
    routes,err:=netlink.RouteGet(peer);if err!=nil || len(routes)==0{return errors.New("no route to WARP")}
    physical,err:=netlink.LinkByIndex(routes[0].LinkIndex);if err!=nil{return err}
    ctx,cancel:=context.WithCancel(context.Background())
    handshakeTimer:=time.AfterFunc(12*time.Second,cancel)
    if fd >= 0 {
        stopWatching, finished := make(chan struct{}), make(chan struct{})
        defer func() { close(stopWatching); <-finished }()
        go func() {
            defer close(finished)
            ticker := time.NewTicker(80*time.Millisecond)
            defer ticker.Stop()
            for {
                select {
                case <-stopWatching: return
                case <-ticker.C:
                    poll := []unix.PollFd{{Fd:int32(fd)}}
                    if n,_ := unix.Poll(poll,0); n>0 && poll[0].Revents & (unix.POLLHUP|unix.POLLERR|unix.POLLNVAL) != 0 {
                        cancel()
                        return
                    }
                }
            }
        }()
    }
    udp,tr,tunnel,rsp,err:=api.ConnectTunnel(ctx,tlsConfig,&quic.Config{EnableDatagrams:true,KeepAlivePeriod:25*time.Second},"https://cloudflareaccess.com",&net.UDPAddr{IP:peer,Port:443},false)
    handshakeTimer.Stop()
    keep:=false
    defer func(){if !keep {cancel();if udp!=nil{udp.Close()};if tunnel!=nil{tunnel.Close()};if tr!=nil{tr.Close()}}}()
    if err!=nil{return err};if rsp==nil || rsp.StatusCode!=200{return errors.New("WARP rejected CONNECT-IP")}
    // Keep outer QUIC packets on the original interface after installing full-tunnel routes.
    raw,err:=udp.SyscallConn();if err!=nil{return err}
    var bindErr error
    if err=raw.Control(func(fd uintptr){bindErr=unix.BindToDevice(int(fd),physical.Attrs().Name)});err!=nil{return err}
    if bindErr!=nil{return bindErr}
    tun,err:=openTun();if err!=nil{return err}
    if err=configure(id);err!=nil{tun.Close();return err}
    var once sync.Once
    sess:=&session{done:make(chan struct{})}
    sess.close=func(){once.Do(func(){cancel();udp.Close();tun.Close();tunnel.Close();tr.Close()})}
    state.current=sess;keep=true
    var pumps sync.WaitGroup;pumps.Add(2)
    go func(){defer pumps.Done();defer sess.close();b:=make([]byte,65535)
        for {n,e:=tun.Read(b);if e!=nil{return};reply,e:=tunnel.WritePacket(b[:n]);if e!=nil{return};if len(reply)>0{if _,e=tun.Write(reply);e!=nil{return}}}
    }()
    go func(){defer pumps.Done();defer sess.close();b:=make([]byte,65535)
        for {n,e:=tunnel.ReadPacket(b,true);if e!=nil{return};if _,e=tun.Write(b[:n]);e!=nil{return}}
    }()
    go func(){pumps.Wait();state.Lock();if state.current==sess{state.current=nil};state.Unlock();close(sess.done)}()
    return nil
}

//export rustvpn_masque_start
func rustvpn_masque_start(fd C.int) *C.char {
    if err:=start(fd);err!=nil{return C.CString(fmt.Sprint(err))};return nil
}

//export rustvpn_masque_stop
func rustvpn_masque_stop(){
    state.Lock();sess:=state.current;state.Unlock()
    if sess!=nil{sess.close();<-sess.done}
}
func main(){}
