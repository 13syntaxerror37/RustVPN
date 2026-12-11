// Linux WARP CONNECT-IP transport linked into the Mustela VPN service.
package main

/*
#include <stdlib.h>
*/
import "C"

import (
    "context"
    "crypto/ecdsa"
    "crypto/rand"
    "crypto/x509"
    "encoding/json"
    "encoding/pem"
    "errors"
    "fmt"
    "math/big"
    "net"
    "os"
    "sync"
    "time"
    "github.com/Diniboy1123/usque/api"
    "github.com/quic-go/quic-go"
    "github.com/vishvananda/netlink"
    "golang.org/x/sys/unix"
)

const device = "mustela0"
const credentials = "/var/lib/mustela/masque.json"

type identity struct { Secret []byte; Pin, Endpoint, IPv4, IPv6 string }

func loadIdentity() (identity,error) {
    var id identity
    data, err := os.ReadFile(credentials)
    if err != nil { return id, err }
    err = json.Unmarshal(data, &id)
    return id, err
}

//export mustela_masque_endpoint
func mustela_masque_endpoint() *C.char {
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
    key,err:=x509.ParseECPrivateKey(id.Secret);if err!=nil{return fmt.Errorf("MASQUE client private key: %w", err)}
    block,_:=pem.Decode([]byte(id.Pin));if block==nil{return errors.New("invalid Cloudflare key pin")}
    parsed,err:=x509.ParsePKIXPublicKey(block.Bytes);if err!=nil{return fmt.Errorf("MASQUE Cloudflare peer key: %w", err)}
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

//export mustela_masque_start
func mustela_masque_start(fd C.int) *C.char {
    if err:=start(fd);err!=nil{return C.CString(fmt.Sprint(err))};return nil
}

//export mustela_masque_stop
func mustela_masque_stop(){
    state.Lock();sess:=state.current;state.Unlock()
    if sess!=nil{sess.close();<-sess.done}
}
func main(){}
