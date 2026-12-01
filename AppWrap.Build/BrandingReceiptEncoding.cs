using AppWrap.Core;
using System.Text.Json;

namespace AppWrap.Build;

public static partial class BrandingReceiptEncoding
{
    /// <summary>Streams UTF-8 JSON through the same encoded-byte cap enforced by recipe readers.</summary>
    public static async Task WriteAsync<T>(string path, T value, CancellationToken token, int maximumBytes = BrandingRecipe.MaximumRecipeBytes)
    {
        if (maximumBytes < 1 || maximumBytes > BrandingRecipe.MaximumRecipeBytes) throw new ArgumentOutOfRangeException(nameof(maximumBytes));
        InputRules.SafePath(path); token.ThrowIfCancellationRequested();
        var pending = path + "." + Guid.NewGuid().ToString("N") + ".pending";
        try
        {
            await using (var file = new FileStream(pending, FileMode.CreateNew, FileAccess.Write, FileShare.None, 4096, true))
            await using (var bounded = new BoundedWriteStream(file, maximumBytes))
            {
                await JsonSerializer.SerializeAsync(bounded, value, new JsonSerializerOptions { WriteIndented = true, DefaultBufferSize = 4096, MaxDepth = 32 }, token).ConfigureAwait(false);
                await bounded.FlushAsync(token).ConfigureAwait(false);
            }
            token.ThrowIfCancellationRequested(); File.Move(pending, path, overwrite: false);
        }
        catch (Exception error)
        {
            OperationCleanup.Attach(error, new("Retained", File.Exists(pending) ? [pending] : [], ["Receipt export stopped before publication; encoded JSON is limited to " + maximumBytes + " bytes."]));
            throw;
        }
    }
    private sealed class BoundedWriteStream(Stream target, long limit) : Stream
    {
        private long bytes;
        public override bool CanRead => false;
        public override bool CanSeek => false;
        public override bool CanWrite => true;
        public override long Length => bytes;
        public override long Position { get => bytes; set => throw new NotSupportedException(); }
        private void Reserve(int count)
        {
            if (count > limit - bytes) throw new UserInputException("The offline recipe/source receipt exceeds the supported encoded size (" + limit + " bytes). Reduce source entries or retained draft size; partial owned export paths are listed for recovery.");
            bytes += count;
        }
        public override void Write(byte[] buffer, int offset, int count) { Reserve(count); target.Write(buffer, offset, count); }
        public override void Write(ReadOnlySpan<byte> buffer) { Reserve(buffer.Length); target.Write(buffer); }
        public override ValueTask WriteAsync(ReadOnlyMemory<byte> buffer, CancellationToken cancellationToken = default)
        { cancellationToken.ThrowIfCancellationRequested(); Reserve(buffer.Length); return target.WriteAsync(buffer, cancellationToken); }
        public override Task WriteAsync(byte[] buffer, int offset, int count, CancellationToken cancellationToken)
        { cancellationToken.ThrowIfCancellationRequested(); Reserve(count); return target.WriteAsync(buffer, offset, count, cancellationToken); }
        public override void Flush() => target.Flush();
        public override Task FlushAsync(CancellationToken cancellationToken) => target.FlushAsync(cancellationToken);
        public override int Read(byte[] buffer, int offset, int count) => throw new NotSupportedException();
        public override long Seek(long offset, SeekOrigin origin) => throw new NotSupportedException();
        public override void SetLength(long value) => throw new NotSupportedException();
    }
}
