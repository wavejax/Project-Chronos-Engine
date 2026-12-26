// Compares an archive written by pcd-core with one the older pecd converter
// makes from the same disc, reading both with pecd.
using Concentus.Structs;
using GMWare.M2.Pecd;

string cue = args[0], mine = args[1], theirs = args[2], superCard = args[3], systemCard = args[4];
await new IsoToPecdConverter("pecd", new List<string> { cue }, theirs, superCard, systemCard, false, false).Convert(true);

static string Text(Action<TextWriter> dump) { var writer = new StringWriter(); dump(writer); return writer.ToString(); }
static List<byte[]> Chunks(Func<int, byte[]> read) {
    var chunks = new List<byte[]>();
    try { while (true) chunks.Add(read(chunks.Count)); } catch (ArgumentOutOfRangeException) { }
    return chunks;
}
static float[] Decode(List<byte[]> chunks) {
    var decoder = new OpusDecoder(48000, 2); var frame = new short[960 * 2]; var samples = new List<float>();
    byte[] silence = { 0xfc, 0xff, 0xfe };
    foreach (var chunk in chunks) {
        var packets = new List<byte[]>();
        if (chunk.Length == 0) packets.AddRange(Enumerable.Repeat(silence, 50));
        else {
            int at = 0;
            int Number() { int value = 0, shift = 0; byte b; do { b = chunk[at++]; value |= (b & 127) << shift; shift += 7; } while (b > 127); return value; }
            var lengths = Enumerable.Range(0, Number()).Select(_ => Number()).ToList();
            foreach (int length in lengths) { packets.Add(chunk[at..(at + length)]); at += length; }
        }
        foreach (var packet in packets) {
            if (decoder.Decode(packet, 0, packet.Length, frame, 0, 960, false) != 960) throw new Exception("unexpected packet duration");
            samples.AddRange(frame.Select(sample => sample / 32768f));
        }
    }
    return samples.ToArray();
}

using var a = CdArchive.OpenReadDetect(mine);
using var b = CdArchive.OpenReadDetect(theirs);
var failures = new List<string>();
void Same(string what, bool same) { Console.WriteLine($"{(same ? "same     " : "DIFFERENT")} {what}"); if (!same) failures.Add(what); }
string tracks = Text(a.DumpTocDetails);
Same("track table", tracks == Text(b.DumpTocDetails));
Same("audio description", Text(a.DumpAudzInfo) == Text(b.DumpAudzInfo));
var (dataA, dataB) = (Chunks(a.GetDataChunk), Chunks(b.GetDataChunk));
Same($"data ({dataA.Count} chunks)", dataA.Count == dataB.Count && dataA.Zip(dataB).All(pair => pair.First.AsSpan().SequenceEqual(pair.Second)));
var (audioA, audioB) = (Chunks(i => a.GetChunk(true, i)), Chunks(i => b.GetChunk(true, i)));
Same($"length of the audio ({audioA.Count} seconds)", audioA.Count == audioB.Count);
Console.WriteLine($"          size of the audio: {audioA.Sum(c => c.Length)} and {audioB.Sum(c => c.Length)} bytes");
var (soundA, soundB) = (Decode(audioA), Decode(audioB));
double error = 0, energy = 0;
for (int i = 0; i < Math.Min(soundA.Length, soundB.Length); i++) { error += Math.Pow(soundA[i] - soundB[i], 2); energy += Math.Pow(soundB[i], 2); }
double decibels = 10 * Math.Log10(energy / Math.Max(error, 1e-12));
Same($"sound (difference {decibels:F1} dB below the music)", soundA.Length == soundB.Length && decibels > 15);
foreach (string section in new[] { "mine", "theirs" }) Directory.CreateDirectory(Path.Combine(Path.GetDirectoryName(mine)!, section));
a.DumpSections(Path.Combine(Path.GetDirectoryName(mine)!, "mine")); b.DumpSections(Path.Combine(Path.GetDirectoryName(mine)!, "theirs"));
foreach (string name in new[] { "arch", "bios", "bio2" })
    Same($"{name} section", File.ReadAllBytes(Path.Combine(Path.GetDirectoryName(mine)!, "mine", name)).AsSpan().SequenceEqual(File.ReadAllBytes(Path.Combine(Path.GetDirectoryName(mine)!, "theirs", name))));
Console.WriteLine(tracks);
return failures.Count;
