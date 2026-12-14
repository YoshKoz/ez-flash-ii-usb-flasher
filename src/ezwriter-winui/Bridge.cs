using System.Collections.Concurrent;
using System.Diagnostics;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace EzWriter;

/// <summary>
/// Talks to ezwriter-bridge.exe over JSON lines. One request at a time: the bridge
/// drives the hardware sequentially and the egui app never overlapped operations either.
/// </summary>
public sealed class Bridge : IDisposable
{
    private readonly Process _proc;
    private readonly ConcurrentDictionary<long, Pending> _pending = new();
    private readonly SemaphoreSlim _gate = new(1, 1);
    private long _nextId;

    private sealed record Pending(TaskCompletionSource<JsonNode?> Done, Action<long, long>? Progress, Action<string>? Log);

    public Bridge()
    {
        var exe = Path.Combine(AppContext.BaseDirectory, "ezwriter-bridge.exe");
        _proc = new Process
        {
            StartInfo = new ProcessStartInfo(exe)
            {
                WorkingDirectory = AppContext.BaseDirectory,
                RedirectStandardInput = true,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
                StandardOutputEncoding = Encoding.UTF8,
                StandardInputEncoding = new UTF8Encoding(false),
                UseShellExecute = false,
                CreateNoWindow = true,
            },
        };
        _proc.Start();
        _ = Task.Run(ReadLoop);
        _ = Task.Run(() => _proc.StandardError.ReadToEnd());
    }

    public async Task<JsonNode?> Call(string cmd, object? args = null, Action<long, long>? progress = null, Action<string>? log = null)
    {
        await _gate.WaitAsync();
        try
        {
            var id = Interlocked.Increment(ref _nextId);
            var req = args is null ? new JsonObject() : JsonSerializer.SerializeToNode(args)!.AsObject();
            req["id"] = id;
            req["cmd"] = cmd;
            var pending = new Pending(new TaskCompletionSource<JsonNode?>(TaskCreationOptions.RunContinuationsAsynchronously), progress, log);
            _pending[id] = pending;
            await _proc.StandardInput.WriteLineAsync(req.ToJsonString());
            await _proc.StandardInput.FlushAsync();
            return await pending.Done.Task;
        }
        finally
        {
            _gate.Release();
        }
    }

    private async Task ReadLoop()
    {
        while (await _proc.StandardOutput.ReadLineAsync() is { } line)
        {
            JsonNode? msg;
            try { msg = JsonNode.Parse(line); } catch (JsonException) { continue; }
            if (msg is null) continue;
            var id = msg["id"]?.GetValue<long>() ?? 0;
            if (!_pending.TryGetValue(id, out var p)) continue;
            switch (msg["event"]?.GetValue<string>())
            {
                case "progress":
                    p.Progress?.Invoke(msg["done"]!.GetValue<long>(), msg["total"]!.GetValue<long>());
                    break;
                case "log":
                    p.Log?.Invoke(msg["message"]!.GetValue<string>());
                    break;
                default:
                    _pending.TryRemove(id, out _);
                    if (msg["ok"]?.GetValue<bool>() == true) p.Done.TrySetResult(msg["result"]);
                    else p.Done.TrySetException(new BridgeException(msg["error"]?.GetValue<string>() ?? "unknown error"));
                    break;
            }
        }
        foreach (var p in _pending.Values)
            p.Done.TrySetException(new BridgeException("ezwriter-bridge exited unexpectedly"));
    }

    public void Dispose()
    {
        try { _proc.StandardInput.Close(); if (!_proc.WaitForExit(2000)) _proc.Kill(); } catch (InvalidOperationException) { }
        _proc.Dispose();
    }
}

public sealed class BridgeException(string message) : Exception(message);
