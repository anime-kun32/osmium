using System;
using System.Runtime.InteropServices.JavaScript;
using System.Runtime.Versioning;

/// The page's entry: osu!.exe's bytes in, "<English table>\0<build lines>" (or "error:<message>") out.
[SupportedOSPlatform("browser")]
public static partial class WebLocdump
{
    [JSExport]
    public static string Run(byte[] exe)
    {
        try { var r = Locdump.Read(exe); return r[0] + "\0" + r[1]; }
        catch (Exception e) { return "error:" + (e.InnerException ?? e).Message; }
    }

    public static void Main() { }
}
