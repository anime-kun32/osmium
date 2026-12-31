using System;
using System.IO;
using System.Reflection;
using System.Resources;
using System.Runtime.CompilerServices;

// locdump <osu!.exe> <out.txt> <version.txt> [<images folder>]: let the game's own startup code read its English table
// (osu.Properties.Resources "en") and write it out, and write the game's build ("<yyyymmdd>.<n>", then its int build number) found by
// reflection. With a folder, the updater window's images are written there too (web/build.sh: the browser build's start page).
// Run by osmium (crates/osm-assets/src/local.rs) on the user's own osu!.exe.
var pe = File.ReadAllBytes(args[0]);
// osu!.exe is 32-bit only (CorFlags 32BITREQUIRED); clear the flag so a 64-bit runtime loads it. CLI header = data directory 14.
int opt = BitConverter.ToInt32(pe, 0x3c) + 24;
int dd = opt + (BitConverter.ToUInt16(pe, opt) == 0x20b ? 112 : 96);
int cli = RvaToOffset(pe, BitConverter.ToInt32(pe, dd + 14 * 8));
pe[cli + 16] &= unchecked((byte)~0x02);
var asm = Assembly.Load(pe);
RuntimeHelpers.RunModuleConstructor(asm.ManifestModule.ModuleHandle);
File.WriteAllText(args[1], new ResourceManager("osu.Properties.Resources", asm).GetString("en"));
File.WriteAllText(args[2], FindVersion(asm));
if (args.Length > 3) WriteImages(asm, args[3], "updater_logo", "updater_grid1");
// the crash window's picture and the editor dialogs' ones, next to the table
WriteImages(asm, Path.GetDirectoryName(Path.GetFullPath(args[1]))!, "osu_crash", "glassbutton", "redbullet", "greenbullet", "add", "sub");

// Image resources as their files. They are serialized Bitmaps, which this runtime can't build on every OS: the image file inside the
// resource's raw data is found by its signature instead. The data comes from whichever loaded assembly holds the game's resources once
// its startup code has run (the ResourceManager above made them available).
static void WriteImages(Assembly asm, string dir, params string[] names)
{
    Directory.CreateDirectory(dir);
    var left = new System.Collections.Generic.HashSet<string>(names);
    foreach (var a in AppDomain.CurrentDomain.GetAssemblies())
    {
        string[] res;
        try { res = a.GetManifestResourceNames(); } catch (Exception) { continue; }
        foreach (var r in res)
        {
            if (!r.EndsWith(".resources")) continue;
            Stream s;
            try { s = a.GetManifestResourceStream(r); } catch (Exception) { continue; }
            if (s == null) continue;
            ResourceReader reader;
            try { reader = new ResourceReader(s); } catch (Exception) { continue; }
            foreach (var n in names)
            {
                if (!left.Contains(n)) continue;
                try
                {
                    reader.GetResourceData(n, out _, out var data);
                    var img = ImageIn(data, out var ext);
                    if (img == null) continue;
                    File.WriteAllBytes(Path.Combine(dir, n + ext), img);
                    left.Remove(n);
                }
                catch (ArgumentException) { }
            }
        }
    }
    if (left.Count > 0) throw new InvalidOperationException("images not found in osu!.exe: " + string.Join(", ", left));
}

// the PNG / GIF / JPEG file inside a resource's raw data (PNG up to its IEND chunk; the others to the data's end).
// No tuples or ranges: the net40 build (Windows) has neither.
static byte[] ImageIn(byte[] d, out string ext)
{
    byte[] Cut(int from, int to) { var r = new byte[to - from]; Array.Copy(d, from, r, 0, r.Length); return r; }
    int Find(byte[] sig) { for (int i = 0; i + sig.Length <= d.Length; i++) { int k = 0; while (k < sig.Length && d[i + k] == sig[k]) k++; if (k == sig.Length) return i; } return -1; }
    int p = Find(new byte[] { 0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A });
    if (p >= 0)
    {
        int e = Find(new byte[] { 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82 });
        if (e > p) { ext = ".png"; return Cut(p, e + 8); }
    }
    p = Find(new byte[] { 0x47, 0x49, 0x46, 0x38 });
    if (p >= 0) { ext = ".gif"; return Cut(p, d.Length); }
    p = Find(new byte[] { 0xFF, 0xD8, 0xFF });
    if (p >= 0) { ext = ".jpg"; return Cut(p, d.Length); }
    ext = null;
    return null;
}

// The static class holding the build: a static string "<yyyymmdd>.<n>" (what shows after "b") next to
// a static int equal to its date part (the db / client version). Names change every build, so it is found by that shape.
static string FindVersion(Assembly asm)
{
    const BindingFlags F = BindingFlags.Static | BindingFlags.NonPublic | BindingFlags.Public | BindingFlags.DeclaredOnly;
    Type[] types;
    try { types = asm.GetTypes(); } catch (ReflectionTypeLoadException e) { types = Array.FindAll(e.Types, t => t != null)!; }
    // Mono (Android) gives up on the whole list when a type needs an assembly it lacks: each row of the type table on its own
    catch (FileNotFoundException) { types = TypesOneByOne(asm.ManifestModule); }
    foreach (var t in types)
    {
        if (!(t.IsAbstract && t.IsSealed) || t.IsGenericTypeDefinition) continue;
        // field types can reference framework-only assemblies (System.Runtime.Remoting) this runtime lacks: such types are skipped
        try
        {
            var fs = t.GetFields(F);
            if (!Array.Exists(fs, f => f.FieldType == typeof(int)) || !Array.Exists(fs, f => f.FieldType == typeof(string))) continue;
            foreach (var f in fs)
            {
                if (f.FieldType != typeof(string) || f.GetValue(null) is not string v) continue;
                var m = System.Text.RegularExpressions.Regex.Match(v, @"^(\d{8})\.\d+$");
                if (!m.Success) continue;
                int build = int.Parse(m.Groups[1].Value);
                if (Array.Exists(fs, g => g.FieldType == typeof(int) && (int)g.GetValue(null)! == build)) return v + "\n" + build;
            }
        }
        catch (Exception) { }
    }
    throw new InvalidOperationException("game build version not found in osu!.exe");
}

static Type[] TypesOneByOne(Module module)
{
    var types = new System.Collections.Generic.List<Type>();
    for (int token = 0x02000001; ; token++)
    {
        try { types.Add(module.ResolveType(token)); }
        catch (ArgumentOutOfRangeException) { return types.ToArray(); }
        catch (Exception) { }
    }
}

static int RvaToOffset(byte[] pe, int rva)
{
    int coff = BitConverter.ToInt32(pe, 0x3c) + 4;
    int secs = coff + 20 + BitConverter.ToUInt16(pe, coff + 16);
    for (int n = 0; n < BitConverter.ToUInt16(pe, coff + 2); n++)
    {
        int s = secs + n * 40, vsize = BitConverter.ToInt32(pe, s + 8), va = BitConverter.ToInt32(pe, s + 12), raw = BitConverter.ToInt32(pe, s + 20);
        if (rva >= va && rva < va + vsize) return raw + rva - va;
    }
    throw new BadImageFormatException("rva");
}
