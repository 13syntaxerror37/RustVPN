package main

import "C"
import (
    "context"
    "errors"
    "fmt"
    "io"
    "net"
    "strconv"
    "sync"
    "syscall"
    "time"
    "github.com/vishvananda/netlink"
    pt "gitlab.torproject.org/tpo/anti-censorship/pluggable-transports/goptlib"
    "gitlab.torproject.org/tpo/anti-censorship/pluggable-transports/lyrebird/transports/obfs4"
    "golang.org/x/sys/unix"
)

var bridge struct {sync.Mutex; stop context.CancelFunc; done chan struct{}}

func listenBridge(endpoint,cert,iat string) (int,error) {
    bridge.Lock();defer bridge.Unlock()
    if bridge.stop!=nil{return 0,errors.New("an obfs4 bridge is already active")}
    peer,err:=net.ResolveTCPAddr("tcp4",endpoint);if err!=nil{return 0,err}
    routes,err:=netlink.RouteGet(peer.IP);if err!=nil||len(routes)==0{return 0,errors.New("no route to bridge")}
    uplink,err:=netlink.LinkByIndex(routes[0].LinkIndex);if err!=nil{return 0,err}
    factory,err:=new(obfs4.Transport).ClientFactory("");if err!=nil{return 0,err}
    params:=pt.Args{};params.Add("cert",cert);params.Add("iat-mode",iat)
    if _,err=factory.ParseArgs(&params);err!=nil{return 0,errors.New("invalid Riseup bridge parameters")}
    dialer:=net.Dialer{Timeout:8*time.Second, Control:func(_, _ string,c syscall.RawConn)error{
        var bind error;err:=c.Control(func(fd uintptr){bind=unix.BindToDevice(int(fd),uplink.Attrs().Name)})
        if err!=nil{return err};return bind
    }}
    listener,err:=net.Listen("tcp4","127.0.0.1:0");if err!=nil{return 0,err}
    ctx,cancel:=context.WithCancel(context.Background());done:=make(chan struct{})
    bridge.stop,bridge.done=cancel,done
    go func(){
        defer close(done);defer listener.Close()
        stopListen:=context.AfterFunc(ctx,func(){listener.Close()});defer stopListen()
        for {
            local,err:=listener.Accept();if err!=nil{return}
            func(){
                defer local.Close()
                args,err:=factory.ParseArgs(&params);if err!=nil{return}
                remote,err:=factory.Dial("tcp4",endpoint,func(network,address string)(net.Conn,error){
                    return dialer.DialContext(ctx,network,address)
                },args);if err!=nil{return};defer remote.Close()
                stop:=context.AfterFunc(ctx,func(){remote.Close();local.Close()});defer stop()
                copied:=make(chan struct{})
                go func(){io.Copy(remote,local);remote.Close();close(copied)}()
                io.Copy(local,remote);local.Close();<-copied
            }()
        }
    }()
    return listener.Addr().(*net.TCPAddr).Port,nil
}

//export rustvpn_bridge_open
func rustvpn_bridge_open(endpoint,cert,iat *C.char) *C.char {
    port,err:=listenBridge(C.GoString(endpoint),C.GoString(cert),C.GoString(iat))
    if err!=nil{return C.CString(fmt.Sprint(err))};return C.CString(strconv.Itoa(port))
}

//export rustvpn_bridge_stop
func rustvpn_bridge_stop(){
    bridge.Lock();defer bridge.Unlock()
    if bridge.stop!=nil{bridge.stop();<-bridge.done;bridge.stop=nil}
}
