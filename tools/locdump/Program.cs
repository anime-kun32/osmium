using System.IO;

// locdump <osu!.exe> <out.txt> <version.txt>: the game's English table and build (see Locdump.cs), written out. Run by osmium
// (crates/osm-assets/src/local.rs) on the user's own osu!.exe.
var r = Locdump.Read(File.ReadAllBytes(args[0]));
File.WriteAllText(args[1], r[0]);
File.WriteAllText(args[2], r[1]);
