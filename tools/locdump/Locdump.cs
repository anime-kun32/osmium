using System;
using System.Collections.Generic;
using System.Reflection;
using System.Resources;
using System.Runtime.CompilerServices;

/// Lets the game's own startup code read its English table (osu.Properties.Resources "en") and finds the game's build ("<yyyymmdd>.<n>",
/// then its int build number) by reflection. Shared by the console helper (Program.cs) and its browser build (web/locdump).
public static class Locdump
{
    /// [the English table, the build lines] of osu!.exe's bytes
    public static string[] Read(byte[] pe)
    {
        // osu!.exe is 32-bit only (CorFlags 32BITREQUIRED); clear the flag so a 64-bit runtime loads it. CLI header = data directory 14.
        int opt = BitConverter.ToInt32(pe, 0x3c) + 24;
        int dd = opt + (BitConverter.ToUInt16(pe, opt) == 0x20b ? 112 : 96);
        int cli = RvaToOffset(pe, BitConverter.ToInt32(pe, dd + 14 * 8));
        pe[cli + 16] &= unchecked((byte)~0x02);
        var asm = Assembly.Load(pe);
        RuntimeHelpers.RunModuleConstructor(asm.ManifestModule.ModuleHandle);
        return new[] { new ResourceManager("osu.Properties.Resources", asm).GetString("en"), FindVersion(asm) };
    }

    // The static class holding the build: a static string "<yyyymmdd>.<n>" (what shows after "b") next to
    // a static int equal to its date part (the db / client version). Names change every build, so it is found by that shape.
    static string FindVersion(Assembly asm)
    {
        const BindingFlags F = BindingFlags.Static | BindingFlags.NonPublic | BindingFlags.Public | BindingFlags.DeclaredOnly;
        Type[] types;
        try { types = asm.GetTypes(); }
        catch (ReflectionTypeLoadException e) { types = Array.FindAll(e.Types, t => t != null)!; }
        // Mono (the browser build) fails the whole call on a type it can't load (osu!.exe's Windows Forms ones): type by type instead
        catch (Exception) { types = LoadableTypes(asm.ManifestModule); }
        foreach (var t in types)
        {
            if (!(t.IsAbstract && t.IsSealed) || t.IsGenericTypeDefinition) continue;
            FieldInfo[] fs;
            try { fs = t.GetFields(F); } catch (Exception) { continue; }
            if (!Array.Exists(fs, f => f.FieldType == typeof(int)) || !Array.Exists(fs, f => f.FieldType == typeof(string))) continue;
            try
            {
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

    /// Every TypeDef row of the module that loads.
    static Type[] LoadableTypes(Module m)
    {
        var list = new List<Type>();
        for (int row = 1; ; row++)
        {
            try { list.Add(m.ResolveType(0x02000000 | row)); }
            catch (ArgumentException) { break; } // past the last row
            catch (Exception) { }
        }
        return list.ToArray();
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
}
