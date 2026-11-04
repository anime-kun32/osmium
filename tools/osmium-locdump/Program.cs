using System;
using System.IO;
using System.Reflection;
using System.Resources;
using System.Runtime.CompilerServices;

// osmium-locdump <osu!.exe> <out.txt>: let the game's own startup code read its English table (osu.Properties.Resources "en")
// and write it out. Run by osmium (crates/osm-assets/src/loc.rs) instead of hardcoding the per-build RC4 key.
var pe = File.ReadAllBytes(args[0]);
// osu!.exe is 32-bit only (CorFlags 32BITREQUIRED); clear the flag so a 64-bit runtime loads it. CLI header = data directory 14.
int opt = BitConverter.ToInt32(pe, 0x3c) + 24;
int dd = opt + (BitConverter.ToUInt16(pe, opt) == 0x20b ? 112 : 96);
int cli = RvaToOffset(pe, BitConverter.ToInt32(pe, dd + 14 * 8));
pe[cli + 16] &= unchecked((byte)~0x02);
var asm = Assembly.Load(pe);
RuntimeHelpers.RunModuleConstructor(asm.ManifestModule.ModuleHandle);
File.WriteAllText(args[1], new ResourceManager("osu.Properties.Resources", asm).GetString("en"));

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
