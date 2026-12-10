package main

import "C"

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/url"
	"strings"
	"syscall"
	"time"

	"golang.org/x/sys/unix"
)

const (
	warpAPI = "api.cloudflareclient.com"
	// Match the service's temporary registration-only firewall exception.
	registrationMark = 42428
)

func controlClient(host string) (*http.Client, func()) {
	dialer := net.Dialer{
		Timeout: 4 * time.Second,
		Control: func(_, _ string, conn syscall.RawConn) error {
			var markErr error
			if err := conn.Control(func(fd uintptr) {
				markErr = unix.SetsockoptInt(int(fd), unix.SOL_SOCKET, unix.SO_MARK, registrationMark)
			}); err != nil {
				return err
			}
			return markErr
		},
	}
	noRedirect := func(_ *http.Request, _ []*http.Request) error { return http.ErrUseLastResponse }
	bootstrap := &http.Transport{
		DialContext: func(ctx context.Context, _, address string) (net.Conn, error) {
			if address != "cloudflare-dns.com:443" {
				return nil, fmt.Errorf("unexpected WARP DNS bootstrap host")
			}
			return dialer.DialContext(ctx, "tcp4", "1.1.1.1:443")
		},
	}
	resolver := &http.Client{Transport: bootstrap, Timeout: 4 * time.Second, CheckRedirect: noRedirect}
	transport := &http.Transport{
		DialContext: func(ctx context.Context, _, address string) (net.Conn, error) {
			if address != host+":443" {
				return nil, fmt.Errorf("unexpected VPN control host")
			}
			request, err := http.NewRequestWithContext(ctx, http.MethodGet,
				"https://cloudflare-dns.com/dns-query?name="+url.QueryEscape(host)+"&type=A", nil)
			if err != nil {
				return nil, err
			}
			request.Header.Set("Accept", "application/dns-json")
			response, err := resolver.Do(request)
			if err != nil {
				return nil, fmt.Errorf("VPN control DNS bootstrap: %w", err)
			}
			defer response.Body.Close()
			var dns struct {
				Status int
				Answer []struct { Type int; Data string }
			}
			if response.StatusCode != http.StatusOK ||
				json.NewDecoder(io.LimitReader(response.Body, 8192)).Decode(&dns) != nil || dns.Status != 0 {
				return nil, fmt.Errorf("invalid WARP API DNS bootstrap reply (HTTP %d)", response.StatusCode)
			}
			var lastErr error
			for _, answer := range dns.Answer {
				if ip := net.ParseIP(answer.Data); answer.Type == 1 && ip.To4() != nil && ip.IsGlobalUnicast() && !ip.IsPrivate() {
					var conn net.Conn
					conn, lastErr = dialer.DialContext(ctx, "tcp4", net.JoinHostPort(ip.String(), "443"))
					if lastErr == nil {
						return conn, nil
					}
				}
			}
			if lastErr != nil {
				return nil, lastErr
			}
			return nil, fmt.Errorf("WARP API DNS bootstrap returned no IPv4 addresses")
		},
	}
	return &http.Client{Transport: transport, Timeout: 10 * time.Second, CheckRedirect: noRedirect}, func() {
		transport.CloseIdleConnections()
		bootstrap.CloseIdleConnections()
	}
}

//export rustvpn_warp_http
func rustvpn_warp_http(path, token, payload *C.char) *C.char {
	resource := C.GoString(path)
	body := C.GoString(payload)
	method := http.MethodGet
	if body != "" {
		method = http.MethodPost
	}
	request, err := http.NewRequest(method, "https://"+warpAPI+resource, strings.NewReader(body))
	if err != nil || request.URL.Host != warpAPI {
		return C.CString("Invalid WARP registration request")
	}
	request.Header.Set("User-Agent", "1.1.1.1/6.38.9-5641 (Android 16.0.0)")
	request.Header.Set("CF-Client-Version", "a-6.38.9-5641")
	if body != "" {
		request.Header.Set("Content-Type", "application/json; charset=UTF-8")
	}
	if bearer := C.GoString(token); bearer != "" {
		request.Header.Set("Authorization", "Bearer "+bearer)
	}
	client, close := controlClient(warpAPI)
	defer close()
	reply, err := client.Do(request)
	if err != nil {
		// Do not include the full URL, which contains the private device ID.
		if requestError, ok := err.(*url.Error); ok {
			err = requestError.Err
		}
		return C.CString("Cloudflare WARP HTTPS request failed: " + err.Error())
	}
	defer reply.Body.Close()
	if reply.StatusCode < 200 || reply.StatusCode >= 300 {
		return C.CString(fmt.Sprintf("Cloudflare WARP API returned HTTP %d", reply.StatusCode))
	}
	data, err := io.ReadAll(io.LimitReader(reply.Body, 65537))
	if err != nil || len(data) > 65536 || strings.ContainsRune(string(data), 0) {
		return C.CString("Could not read Cloudflare WARP API response")
	}
	return C.CString("ok\n"+string(data))
}

//export rustvpn_control_get
func rustvpn_control_get(target *C.char) *C.char {
	addr, err := url.Parse(C.GoString(target))
	if err != nil || addr.Scheme != "https" {
		return C.CString("Invalid VPN control URL")
	}
	switch addr.Host {
	case "api.black.riseup.net", "black.riseup.net", "api.github.com":
	default:
		return C.CString("Unexpected VPN control host")
	}
	client, close := controlClient(addr.Host)
	defer close()
	reply, err := client.Get(addr.String())
	if err != nil {
		return C.CString(err.Error())
	}
	defer reply.Body.Close()
	if reply.StatusCode != http.StatusOK {
		return C.CString(fmt.Sprintf("VPN control endpoint returned HTTP %d", reply.StatusCode))
	}
	data, err := io.ReadAll(io.LimitReader(reply.Body, 65537))
	if err != nil || len(data) > 65536 || strings.ContainsRune(string(data), 0) {
		return C.CString("Invalid VPN control response")
	}
	return C.CString("ok\n"+string(data))
}
