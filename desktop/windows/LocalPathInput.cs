using System.IO;

namespace Momentia.Desktop;

internal static class LocalPathInput
{
    private const int MaximumLength = 32767;
    private static readonly char[] InvalidNameCharacters = Path.GetInvalidFileNameChars();

    // This validates only the spelling. Fixed-volume and identity checks belong
    // to the host, after the user has submitted the path.
    internal static bool TryNormalize(string value, bool output, out string? path)
    {
        path = null;
        string input = value;
        if (input.Length >= 2 && input[0] == '"' && input[^1] == '"')
        {
            input = input[1..^1];
        }
        if (input.Length is < 3 or > MaximumLength ||
            input[0] is not (>= 'A' and <= 'Z' or >= 'a' and <= 'z') ||
            input[1] != ':' || input[2] is not ('\\' or '/'))
        {
            return false;
        }

        string remainder = input[3..].Replace('/', '\\');
        if (!output)
        {
            remainder = remainder.TrimEnd('\\');
        }
        if (remainder.Length == 0 && output || remainder.Length > 0 && remainder.Split('\\').Any(part => !IsComponent(part)))
        {
            return false;
        }

        string candidate = input[..2] + "\\" + remainder;
        if (output)
        {
            string extension = Path.GetExtension(candidate);
            if (extension.Length == 0)
            {
                candidate += ".mp4";
            }
            else if (!extension.Equals(".mp4", StringComparison.OrdinalIgnoreCase))
            {
                return false;
            }
        }
        if (candidate.Length > MaximumLength)
        {
            return false;
        }
        path = candidate;
        return true;
    }

    private static bool IsComponent(string part)
    {
        if (part.Length == 0 || part[^1] is ' ' or '.' || part.IndexOfAny(InvalidNameCharacters) >= 0)
        {
            return false;
        }
        string name = part.Split('.', 2)[0].TrimEnd().ToUpperInvariant();
        return name is not ("CON" or "PRN" or "AUX" or "NUL" or "CONIN$" or "CONOUT$") &&
            !(name.Length == 4 && (name.StartsWith("COM", StringComparison.Ordinal) ||
                name.StartsWith("LPT", StringComparison.Ordinal)) && name[3] is >= '1' and <= '9' or '¹' or '²' or '³');
    }
}
