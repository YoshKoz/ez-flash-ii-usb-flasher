using System.Text;

namespace EzWriter;

/// One Output List entry: the file the user opened and the image that will be burned
/// (a Goomba/PocketNES wrap when the source was not a GBA ROM).
public sealed class RomItem
{
    public required string SourcePath { get; init; }
    public required string BurnPath { get; init; }
    public required long Size { get; init; }
    public string? SaveType { get; init; }
    public long? SaveSize { get; init; }
    public string? WrappedFrom { get; init; }
    public string Title { get; init; } = "";
    public string Code { get; init; } = "";

    public string FileName => Path.GetFileName(SourcePath);
    public string SizeText => $"{Size * 8 / 1048576.0:0.#} Mbit";
    public string SaverText => SaveType ?? "-";

    /// Title and game code straight from the GBA header (0xA0 / 0xAC).
    public static (string Title, string Code) ReadHeader(string path)
    {
        try
        {
            using var f = File.OpenRead(path);
            var buf = new byte[0xB0];
            if (f.Read(buf, 0, buf.Length) < buf.Length) return ("", "");
            static string Ascii(byte[] b, int o, int n) => Encoding.ASCII.GetString(b, o, n).TrimEnd('\0', ' ');
            return (Ascii(buf, 0xA0, 12), Ascii(buf, 0xAC, 4));
        }
        catch (IOException)
        {
            return ("", "");
        }
    }
}
