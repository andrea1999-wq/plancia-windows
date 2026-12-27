package main

import "tailscale.com/net/netmon"

func route(name string) { netmon.UpdateLastKnownDefaultRouteInterface(name) }
