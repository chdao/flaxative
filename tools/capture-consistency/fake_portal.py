#!/usr/bin/env python3
"""A stand-in for xdg-desktop-portal's ScreenCast interface on a private session bus (#589).

libwebrtc's Wayland capturer (BaseCapturerPipeWire) asks the portal for a screen cast and gets
a PipeWire node and a PipeWire fd. This script answers every request at once, with the node of
a synthetic video source (the `solid_source` example) on a private PipeWire daemon, so the real capture path of
`flaxative-capture` (libwebrtc's PipeWire stream, frame queue and our BGRA -> I420 conversion)
runs without a compositor and without touching anybody's screen.

    fake_portal.py <pipewire-socket-path> <node-id-file>

Only the calls libwebrtc makes are implemented: CreateSession, SelectSources, Start and
OpenPipeWireRemote (modules/portal and modules/desktop_capture/linux/wayland/screencast_portal.cc).
"""
import os
import socket
import sys
import time

import gi

gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib  # noqa: E402

BUS_NAME = "org.freedesktop.portal.Desktop"
OBJECT_PATH = "/org/freedesktop/portal/desktop"
XML = """
<node>
  <interface name="org.freedesktop.portal.ScreenCast">
    <method name="CreateSession">
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="o" name="handle" direction="out"/>
    </method>
    <method name="SelectSources">
      <arg type="o" name="session_handle" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="o" name="handle" direction="out"/>
    </method>
    <method name="Start">
      <arg type="o" name="session_handle" direction="in"/>
      <arg type="s" name="parent_window" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="o" name="handle" direction="out"/>
    </method>
    <method name="OpenPipeWireRemote">
      <arg type="o" name="session_handle" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="h" name="fd" direction="out"/>
    </method>
    <property name="AvailableSourceTypes" type="u" access="read"/>
    <property name="AvailableCursorModes" type="u" access="read"/>
    <property name="version" type="u" access="read"/>
  </interface>
  <interface name="org.freedesktop.portal.Session">
    <method name="Close"/>
  </interface>
</node>
"""

socket_path, node_file = sys.argv[1], sys.argv[2]


def node_id():
    for _ in range(200):
        try:
            with open(node_file) as f:
                text = f.read().strip()
            if text:
                return int(text)
        except FileNotFoundError:
            pass
        time.sleep(0.05)
    raise SystemExit("fake_portal: no node id")


def request_path(sender, token):
    return "/org/freedesktop/portal/desktop/request/%s/%s" % (sender[1:].replace(".", "_"), token)


def respond(conn, sender, path, results):
    def emit():
        conn.emit_signal(sender, path, "org.freedesktop.portal.Request", "Response",
                         GLib.Variant("(ua{sv})", (0, results)))
        return False
    # After the method's reply, as the real portal does.
    GLib.timeout_add(20, emit)


def on_call(conn, sender, path, iface, method, params, invocation):
    if iface == "org.freedesktop.portal.Session":
        invocation.return_value(None)
        return
    if method == "CreateSession":
        opts = params.unpack()[0]
        req = request_path(sender, opts["handle_token"])
        session = "/org/freedesktop/portal/desktop/session/%s/%s" % (
            sender[1:].replace(".", "_"), opts["session_handle_token"])
        invocation.return_value(GLib.Variant("(o)", (req,)))
        respond(conn, sender, req, {"session_handle": GLib.Variant("s", session)})
    elif method in ("SelectSources", "Start"):
        opts = params.unpack()[-1]
        req = request_path(sender, opts["handle_token"])
        invocation.return_value(GLib.Variant("(o)", (req,)))
        results = {}
        if method == "Start":
            results["streams"] = GLib.Variant(
                "a(ua{sv})", [(node_id(), {"source_type": GLib.Variant("u", 1)})])
        respond(conn, sender, req, results)
    elif method == "OpenPipeWireRemote":
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        s.connect(socket_path)
        fds = Gio.UnixFDList.new()
        index = fds.append(s.fileno())
        s.close()
        invocation.return_value_with_unix_fd_list(GLib.Variant("(h)", (index,)), fds)
    else:
        invocation.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", method)


def on_get(conn, sender, path, iface, prop):
    return GLib.Variant("u", {"AvailableSourceTypes": 1, "AvailableCursorModes": 1,
                              "version": 4}[prop])


def on_bus(conn, name):
    info = Gio.DBusNodeInfo.new_for_xml(XML)
    for iface in info.interfaces:
        conn.register_object(OBJECT_PATH, iface, on_call, on_get, None)
    # Session objects live under their own paths; one subtree answers them all.


def on_name(conn, name):
    print("fake_portal: ready", flush=True)


Gio.bus_own_name(Gio.BusType.SESSION, BUS_NAME, Gio.BusNameOwnerFlags.NONE,
                 on_bus, on_name, lambda *_: sys.exit("fake_portal: lost the name"))
GLib.MainLoop().run()
