// Writes a small Realm file shaped like osu!(lazer)'s beatmap tables (same class and field names, a subset of the fields) for
// osm-db's tests: 300 sets of 2 difficulties (inner cluster nodes, keys past 255), short / medium / big strings, a null title, a
// deleted and a protected set; star ratings s + d/2 (set 5's second difficulty -1: not rated yet), MD5s "md5-<s>-<d>", beatmap online
// ids 5000 + 2s + d (set 7: -1). Skins: "Skin 0" and "Skin 1" in stable's format, a deleted, a protected and an Argon one. usage: gen <out.realm>
using Realms;
var path = Path.GetFullPath(args[0]);
File.Delete(path);
var tmp = path + ".tmp";
File.Delete(tmp);
using (var realm = Realm.GetInstance(new RealmConfiguration(tmp) { Schema = new[] { typeof(BeatmapSet), typeof(Beatmap), typeof(BeatmapMetadata), typeof(RealmUser), typeof(RealmNamedFileUsage), typeof(RealmFile), typeof(Ruleset), typeof(Skin) } })) {
    realm.Write(() => {
        var rulesets = Enumerable.Range(0, 4).Select(i => realm.Add(new Ruleset { ShortName = new[] { "osu", "taiko", "fruits", "mania" }[i], OnlineID = i })).ToArray();
        for (int s = 0; s < 300; s++) {
            var set = realm.Add(new BeatmapSet { ID = Guid.NewGuid(), OnlineID = s == 7 ? -1 : 1000 + s, Status = s % 5 - 1, DeletePending = s == 3, Protected = s == 4 });
            var meta = realm.Add(new BeatmapMetadata { Artist = $"Artist {s}", Title = s == 9 ? null : s == 10 ? new string('t', 100) : s == 11 ? new string('T', 5000) : $"Title {s}",
                Author = new RealmUser { Username = $"mapper{s}" }, PreviewTime = s * 10, AudioFile = "audio.mp3" });
            for (int d = 0; d < 2; d++) set.Beatmaps.Add(realm.Add(new Beatmap { ID = Guid.NewGuid(), DifficultyName = $"Diff {d}", StarRating = s == 5 && d == 1 ? -1 : s + d / 2.0, MD5Hash = $"md5-{s}-{d}", OnlineID = s == 7 ? -1 : 5000 + s * 2 + d, Ruleset = rulesets[(s + d) % 4], Metadata = meta, BeatmapSet = set }));
            foreach (var name in new[] { "audio.mp3", $"map {s}.osu", "sb/bg.jpg" }) {
                var hash = Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(name + s))).ToLowerInvariant();
                set.Files.Add(new RealmNamedFileUsage { File = realm.Find<RealmFile>(hash) ?? realm.Add(new RealmFile { Hash = hash }), Filename = name });
            }
        }
        foreach (var (name, type, deleted, prot) in new[] { ("Skin 0", "LegacySkin", false, false), ("Skin 1", "LegacySkin", false, false), ("Deleted", "LegacySkin", true, false), ("Classic", "DefaultLegacySkin", false, true), ("Argon (modified)", "ArgonSkin", false, false) }) {
            var skin = realm.Add(new Skin { ID = Guid.NewGuid(), Name = name, InstantiationInfo = $"osu.Game.Skinning.{type}, osu.Game", DeletePending = deleted, Protected = prot });
            foreach (var file in new[] { "skin.ini", "fonts/score-0.png" }) {
                var hash = Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(file + name))).ToLowerInvariant();
                skin.Files.Add(new RealmNamedFileUsage { File = realm.Add(new RealmFile { Hash = hash }), Filename = file });
            }
        }
    });
    realm.WriteCopy(new RealmConfiguration(path));
}
foreach (var f in Directory.GetFiles(Path.GetDirectoryName(path)!, Path.GetFileName(tmp) + "*")) File.Delete(f);
foreach (var d in Directory.GetDirectories(Path.GetDirectoryName(path)!, Path.GetFileName(tmp) + "*")) Directory.Delete(d, true);

[MapTo("BeatmapSet")] public partial class BeatmapSet : IRealmObject { [PrimaryKey] public Guid ID { get; set; } public int OnlineID { get; set; } public IList<Beatmap> Beatmaps { get; } public IList<RealmNamedFileUsage> Files { get; } public int Status { get; set; } public bool DeletePending { get; set; } public bool Protected { get; set; } }
[MapTo("Beatmap")] public partial class Beatmap : IRealmObject { [PrimaryKey] public Guid ID { get; set; } public string DifficultyName { get; set; } public double StarRating { get; set; } public string MD5Hash { get; set; } public int OnlineID { get; set; } public Ruleset Ruleset { get; set; } public BeatmapMetadata Metadata { get; set; } public BeatmapSet BeatmapSet { get; set; } }
[MapTo("BeatmapMetadata")] public partial class BeatmapMetadata : IRealmObject { public string Title { get; set; } public string Artist { get; set; } public RealmUser Author { get; set; } public int PreviewTime { get; set; } public string AudioFile { get; set; } }
public partial class RealmUser : IEmbeddedObject { public string Username { get; set; } }
public partial class RealmNamedFileUsage : IEmbeddedObject { public RealmFile File { get; set; } public string Filename { get; set; } }
[MapTo("File")] public partial class RealmFile : IRealmObject { [PrimaryKey] public string Hash { get; set; } }
[MapTo("Ruleset")] public partial class Ruleset : IRealmObject { [PrimaryKey] public string ShortName { get; set; } public int OnlineID { get; set; } }
[MapTo("Skin")] public partial class Skin : IRealmObject { [PrimaryKey] public Guid ID { get; set; } public string Name { get; set; } public string InstantiationInfo { get; set; } public IList<RealmNamedFileUsage> Files { get; } public bool DeletePending { get; set; } public bool Protected { get; set; } }
