using System.Buffers;
using System.IO;
using System.Text;
using System.Text.Json;

namespace Looment.Desktop;

internal interface IHostSession : IAsyncDisposable
{
    Task<T> CallAsync<T>(string operation, object arguments, CancellationToken cancellation = default);
}

internal sealed class HostFault(string code, long? currentRevision = null, AssetKey? currentAsset = null)
    : Exception(code)
{
    internal string Code { get; } = code;
    internal long? CurrentRevision { get; } = currentRevision;
    internal AssetKey? CurrentAsset { get; } = currentAsset;
}

internal static class Protocol
{
    internal const int Version = 1;
    private static readonly UTF8Encoding StrictUtf8 = new(false, true);
    internal static readonly JsonSerializerOptions Json = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.SnakeCaseLower,
        PropertyNameCaseInsensitive = false,
        RespectNullableAnnotations = true,
        RespectRequiredConstructorParameters = true,
        MaxDepth = 48
    };

    internal static readonly int RequestBytes;
    internal static readonly int ReplyBytes;
    internal static readonly int DetailReplyBytes;
    internal static readonly int PageItems;
    internal static readonly int ThumbnailBytes;
    private static readonly HashSet<string> Operations;

    static Protocol()
    {
        using Stream schema = typeof(Protocol).Assembly.GetManifestResourceStream("Looment.Desktop.Protocol.v1.json")
            ?? throw new InvalidOperationException("missing_desktop_protocol");
        using var document = JsonDocument.Parse(schema);
        JsonElement limits = document.RootElement.GetProperty("x-limits");
        RequestBytes = limits.GetProperty("request_bytes").GetInt32();
        ReplyBytes = limits.GetProperty("reply_bytes").GetInt32();
        DetailReplyBytes = limits.GetProperty("detail_reply_bytes").GetInt32();
        PageItems = limits.GetProperty("page_items").GetInt32();
        ThumbnailBytes = limits.GetProperty("thumbnail_png_bytes").GetInt32();
        Operations = document.RootElement.GetProperty("x-operations").EnumerateObject()
            .Select(property => property.Name).ToHashSet(StringComparer.Ordinal);
    }

    internal static byte[] Encode(uint id, string operation, object arguments)
    {
        if (id == 0 || !Operations.Contains(operation))
        {
            throw new HostFault("invalid_command");
        }

        var request = new Request(Version, id, operation, arguments);
        byte[] payload = JsonSerializer.SerializeToUtf8Bytes(request, Json);
        if (payload.Length > RequestBytes)
        {
            throw new HostFault("request_too_large");
        }
        Array.Resize(ref payload, payload.Length + 1);
        payload[^1] = (byte)'\n';
        return payload;
    }

    internal static T Decode<T>(byte[] frame, uint id)
    {
        try
        {
            StrictUtf8.GetCharCount(frame);
            using var document = JsonDocument.Parse(frame, new JsonDocumentOptions { MaxDepth = Json.MaxDepth });
            JsonElement root = document.RootElement;
            if (root.ValueKind != JsonValueKind.Object || root.EnumerateObject().Count() != 4 ||
                root.GetProperty("v").GetInt32() != Version ||
                root.GetProperty("id").GetUInt32() != id)
            {
                throw new HostFault("protocol_error");
            }
            if (root.GetProperty("ok").GetBoolean())
            {
                JsonElement data = root.GetProperty("data");
                return data.ValueKind == JsonValueKind.Object
                    ? data.Deserialize<T>(Json) ?? throw new HostFault("protocol_error")
                    : throw new HostFault("protocol_error");
            }
            JsonElement error = root.GetProperty("error");
            if (error.ValueKind != JsonValueKind.Object || error.EnumerateObject().Any(property =>
                property.Name is not ("code" or "current_revision" or "current_asset")))
            {
                throw new HostFault("protocol_error");
            }
            string? code = error.GetProperty("code").GetString();
            if (code is null || code.Length is < 1 or > 80 || code[0] is < 'a' or > 'z' ||
                code.Any(character => character is not (>= 'a' and <= 'z' or >= '0' and <= '9' or '_')))
            {
                throw new HostFault("protocol_error");
            }
            long? currentRevision = error.TryGetProperty("current_revision", out JsonElement revision)
                ? revision.GetInt64() : null;
            AssetKey? currentAsset = error.TryGetProperty("current_asset", out JsonElement asset)
                ? asset.Deserialize<AssetKey>(Json) : null;
            throw new HostFault(code, currentRevision, currentAsset);
        }
        catch (Exception error) when (error is DecoderFallbackException or JsonException or KeyNotFoundException
            or InvalidOperationException or FormatException or OverflowException)
        {
            throw new HostFault("protocol_error");
        }
    }

    private sealed record Request(int V, uint Id, string Op, object Args);
}

internal sealed class FramedReader(Stream input, int limit)
{
    private readonly byte[] _chunk = new byte[8192];
    private int _position;
    private int _available;

    internal async ValueTask<byte[]> ReadAsync(CancellationToken cancellation, int? frameLimit = null)
    {
        int maximum = frameLimit ?? limit;
        var record = new ArrayBufferWriter<byte>();
        while (true)
        {
            if (_position == _available)
            {
                _available = await input.ReadAsync(_chunk, cancellation).ConfigureAwait(false);
                _position = 0;
                if (_available == 0)
                {
                    throw new HostFault("host_disconnected");
                }
            }
            int newline = Array.IndexOf(_chunk, (byte)'\n', _position, _available - _position);
            int end = newline < 0 ? _available : newline;
            int count = end - _position;
            if (record.WrittenCount + count > maximum + 1)
            {
                throw new HostFault("protocol_error");
            }
            record.Write(_chunk.AsSpan(_position, count));
            _position = newline < 0 ? end : end + 1;
            if (newline >= 0)
            {
                ReadOnlySpan<byte> content = record.WrittenSpan;
                if (!content.IsEmpty && content[^1] == (byte)'\r')
                {
                    content = content[..^1];
                }
                if (content.IsEmpty || content.Length > maximum)
                {
                    throw new HostFault("protocol_error");
                }
                return content.ToArray();
            }
        }
    }
}
