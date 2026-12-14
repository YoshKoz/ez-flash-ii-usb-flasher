using System.Collections.ObjectModel;
using System.Text.Json.Nodes;
using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using Windows.ApplicationModel.DataTransfer;
using Windows.Storage;
using Microsoft.Windows.Storage.Pickers;

namespace EzWriter;

public sealed partial class MainWindow : Window
{
    private readonly Bridge _bridge = new();
    private readonly ObservableCollection<RomItem> _roms = [];
    private readonly ObservableCollection<string> _emuRoms = [];
    private JsonNode? _header;
    private string? _ipsPath;
    private bool _busy;

    public MainWindow()
    {
        InitializeComponent();
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(TitleBar);
        // AppWindow sizes are physical pixels; scale the logical size by the monitor DPI.
        var scale = GetDpiForWindow(Hwnd) / 96.0;
        AppWindow.Resize(new Windows.Graphics.SizeInt32((int)(1280 * scale), (int)(860 * scale)));
        OutputList.ItemsSource = _roms;
        EmuList.ItemsSource = _emuRoms;
        Closed += (_, _) => _bridge.Dispose();
        ShowSelected();
        // EZClient refreshed the device state on start; do the same.
        DispatcherQueue.TryEnqueue(() => Detect_Click(this, new RoutedEventArgs()));
    }

    private RomItem? Selected => OutputList.SelectedItem as RomItem;

    // ---- plumbing ----

    private void Log(string msg)
    {
        DispatcherQueue.TryEnqueue(() =>
        {
            // WinUI TextBox stores line breaks as \r; a bare \n is dropped.
            LogBox.Text += $"[{DateTime.Now:HH:mm:ss}] {msg}\r";
            LogBox.SelectionStart = LogBox.Text.Length;
            StatusText.Text = msg;
        });
    }

    private void SetProgress(long done, long total)
    {
        DispatcherQueue.TryEnqueue(() =>
        {
            var f = total > 0 ? (double)done / total : 0;
            Progress.Value = f;
            ProgressText.Text = $"{f:P0}";
        });
    }

    /// Runs one bridge operation with shared busy/progress/error handling.
    private async Task<JsonNode?> Run(string label, string cmd, object? args = null, bool progress = false)
    {
        if (_busy)
        {
            Log("Another operation is still running.");
            return null;
        }
        _busy = true;
        Progress.IsIndeterminate = !progress;
        Progress.Value = 0;
        ProgressText.Text = "";
        Log($"{label}...");
        try
        {
            var r = await _bridge.Call(cmd, args, progress ? SetProgress : null, Log);
            if (r?["message"] is { } m) Log(m.GetValue<string>());
            return r;
        }
        catch (Exception ex)
        {
            Log($"ERROR: {ex.Message}");
            await Message("Operation failed", ex.Message);
            return null;
        }
        finally
        {
            Progress.IsIndeterminate = false;
            _busy = false;
        }
    }

    private nint Hwnd => WinRT.Interop.WindowNative.GetWindowHandle(this);

    [System.Runtime.InteropServices.LibraryImport("user32.dll")]
    private static partial uint GetDpiForWindow(nint hwnd);

    private async Task<IReadOnlyList<string>> PickOpen(bool multi, params string[] exts)
    {
        // WinAppSDK picker: the classic Windows.Storage one fails (E_FAIL) when unpackaged/elevated.
        var p = new FileOpenPicker(AppWindow.Id);
        foreach (var e in exts) p.FileTypeFilter.Add(e);
        if (multi) return (await p.PickMultipleFilesAsync()).Select(f => f.Path).ToList();
        return (await p.PickSingleFileAsync()) is { } f1 ? [f1.Path] : [];
    }

    private async Task<string?> PickSave(string suggested, string kind, params string[] exts)
    {
        var p = new FileSavePicker(AppWindow.Id) { SuggestedFileName = suggested };
        p.FileTypeChoices.Add(kind, exts.ToList());
        return (await p.PickSaveFileAsync())?.Path;
    }

    private async Task<bool> Confirm(string title, string text, string action)
    {
        var d = new ContentDialog
        {
            Title = title,
            Content = new TextBlock { Text = text, TextWrapping = TextWrapping.Wrap },
            PrimaryButtonText = action,
            CloseButtonText = "Cancel",
            DefaultButton = ContentDialogButton.Close,
            XamlRoot = Content.XamlRoot,
        };
        return await d.ShowAsync() == ContentDialogResult.Primary;
    }

    private async Task Message(string title, string text)
    {
        var d = new ContentDialog
        {
            Title = title,
            Content = new TextBlock { Text = text, TextWrapping = TextWrapping.Wrap },
            CloseButtonText = "OK",
            XamlRoot = Content.XamlRoot,
        };
        await d.ShowAsync();
    }

    private static string Str(JsonNode n, string key) => n[key]?.GetValue<string>() ?? "";

    // ---- device ----

    private async void Detect_Click(object sender, RoutedEventArgs e)
    {
        if (await Run("Detecting device", "detect") is { } r) ShowDetect(r);
    }

    private async void Init_Click(object sender, RoutedEventArgs e)
    {
        if (await Run("Uploading firmware", "init") is { } r) ShowDetect(r);
    }

    private void ShowDetect(JsonNode r)
    {
        var (color, text) = r["mode"]?.GetValue<string>() switch
        {
            "active" => (Colors.SeaGreen, "EZ-Writer active (0548:1005)"),
            "bootloader" => (Colors.Orange, "Bootloader (0547:2131): System Config > Initialize Writer"),
            _ => (Colors.IndianRed, "No EZ-Writer found"),
        };
        DeviceDot.Fill = new SolidColorBrush(color);
        DeviceText.Text = text;
        Log(text);
        if (r["header"] is { } h) SetHeader(h);
        else if (r["header_error"] is { } he) Log($"Cartridge: {he.GetValue<string>()}");
    }

    private async void ResetCart_Click(object sender, RoutedEventArgs e) => await Run("Resetting cartridge flash", "reset_cart");

    private async void Eject_Click(object sender, RoutedEventArgs e)
    {
        if (await Run("Ejecting", "eject") is not null) SetHeader(null);
    }

    private async void Update_Click(object sender, RoutedEventArgs e) =>
        await Windows.System.Launcher.LaunchUriAsync(new Uri("https://github.com/YoshKoz/ez-flash-ii-usb-flasher/releases"));

    // ---- ROM Tree (cartridge) ----

    private async void Refresh_Click(object sender, RoutedEventArgs e)
    {
        if (await Run("Reading cartridge", "cart_info") is { } h) SetHeader(h);
    }

    private void SetHeader(JsonNode? h)
    {
        _header = h;
        BoxArt.Source = null;
        if (h is null)
        {
            CartKind.Text = "No cartridge (Refresh List)";
            CartTitle.Text = "";
            CartDetails.Text = "";
            return;
        }
        var size = h["save_size"]!.GetValue<long>();
        var db = h["db_title"]?.GetValue<string>();
        CartKind.Text = "Cartridge";
        CartTitle.Text = db ?? Str(h, "title");
        CartDetails.Text =
            $"Header title: {Str(h, "title")}\n" +
            $"Game code: {Str(h, "code")}\n" +
            $"Maker: {Str(h, "maker")}\n" +
            $"ROM size: {h["rom_size"]!.GetValue<long>() * 8 / 1048576.0:0.#} Mbit\n" +
            $"Saver type: {Str(h, "save_type")}\n" +
            $"Saver size: {size / 1024} KB";
        Log($"Cartridge: {Str(h, "title")} [{Str(h, "code")}]");
        _ = LoadBoxArt(Str(h, "title"), Str(h, "code"));
    }

    private async Task LoadBoxArt(string title, string code)
    {
        try
        {
            var r = await _bridge.Call("boxart", new { title, code });
            if (r?["path"]?.GetValue<string>() is { } p && _header is not null && Str(_header, "code") == code)
                BoxArt.Source = new BitmapImage(new Uri(p));
        }
        catch (BridgeException ex)
        {
            Log($"Box art: {ex.Message}");
        }
    }

    /// Cartridge saver type when the game DB knows it, else the selected ROM's SDK marker.
    private string? EffectiveSaveType()
    {
        if (_header is not null && _header["save_known"]!.GetValue<bool>()) return Str(_header, "save_type");
        return Selected?.SaveType;
    }

    // ---- Output List ----

    private async void OpenRom_Click(object sender, RoutedEventArgs e)
    {
        foreach (var p in await PickOpen(true, ".gba", ".bin", ".gb", ".gbc")) await AddRom(p);
    }

    private async Task AddRom(string path)
    {
        var r = await Run($"Opening {Path.GetFileName(path)}", "rom_inspect", new { path });
        if (r is null) return;
        var burn = Str(r, "source");
        var (title, code) = RomItem.ReadHeader(burn);
        var item = new RomItem
        {
            SourcePath = path,
            BurnPath = burn,
            Size = r["size"]!.GetValue<long>(),
            SaveType = r["save_type"]?.GetValue<string>(),
            SaveSize = r["save_size"]?.GetValue<long>(),
            WrappedFrom = r["wrapped_from"]?.GetValue<string>(),
            Title = title,
            Code = code,
        };
        _roms.Add(item);
        OutputList.SelectedItem = item;
    }

    private void DeleteRom_Click(object sender, RoutedEventArgs e)
    {
        if (Selected is { } s) _roms.Remove(s);
    }

    private void OutputList_SelectionChanged(object sender, SelectionChangedEventArgs e) => ShowSelected();

    private void OutputList_DragOver(object sender, DragEventArgs e)
    {
        if (e.DataView.Contains(StandardDataFormats.StorageItems)) e.AcceptedOperation = DataPackageOperation.Copy;
    }

    private async void OutputList_Drop(object sender, DragEventArgs e)
    {
        if (!e.DataView.Contains(StandardDataFormats.StorageItems)) return;
        foreach (var f in (await e.DataView.GetStorageItemsAsync()).OfType<StorageFile>()) await AddRom(f.Path);
    }

    private void ShowSelected()
    {
        var s = Selected;
        InfoEmpty.Visibility = s is null ? Visibility.Visible : Visibility.Collapsed;
        InfoText.Text = s is null
            ? ""
            : $"ROM name: {s.Title}\n" +
              $"Game code: {s.Code}\n" +
              $"ROM Size: {s.SizeText} ({s.Size} bytes)\n" +
              $"File Name: {s.FileName}\n" +
              $"Saver Type: {s.SaveType ?? "no SDK save-library marker"}\n" +
              $"Saver Size: {(s.SaveSize is { } z ? $"{z / 1024} KB" : "-")}" +
              (s.WrappedFrom is { } w ? $"\nWrapped: {w}" : "");
    }

    private void Views_Click(object sender, RoutedEventArgs e)
    {
        TreePane.Visibility = ViewTree.IsChecked ? Visibility.Visible : Visibility.Collapsed;
        TreeColumn.Width = ViewTree.IsChecked ? new GridLength(300) : new GridLength(0);
        OutputPane.Visibility = ViewOutput.IsChecked ? Visibility.Visible : Visibility.Collapsed;
        OutputRow.Height = ViewOutput.IsChecked ? new GridLength(1, GridUnitType.Star) : new GridLength(0);
    }

    private async void PickIps_Click(object sender, RoutedEventArgs e)
    {
        if ((await PickOpen(false, ".ips")).FirstOrDefault() is { } p)
        {
            _ipsPath = p;
            IpsPath.Text = p;
        }
    }

    private void ClearIps_Click(object sender, RoutedEventArgs e)
    {
        _ipsPath = null;
        IpsPath.Text = "(none)";
    }

    // ---- Operations ----

    private async void Burn_Click(object sender, RoutedEventArgs e)
    {
        if (_roms.Count == 0)
        {
            await Message("Burn", "Open a ROM first (ROM > Open GBA File).");
            return;
        }
        if (_roms.Count > 1)
        {
            await Message("Burn", "Multi-game carts need the EZ loader format, which is not supported yet. Keep one ROM in the Output List.");
            return;
        }
        var rom = _roms[0];
        if (!await Confirm("Burn ROM?", $"This erases and rewrites the cartridge flash with\n{rom.BurnPath}\n\nBack up the cartridge first.", "Burn"))
            return;
        await Run("Writing ROM", "write_rom", new
        {
            path = rom.BurnPath,
            delay_ms = double.IsNaN(DelayMs.Value) ? 50 : (long)DelayMs.Value,
            init = BurnInit.IsChecked == true,
            no_erase = BurnNoErase.IsChecked == true,
            verify = BurnVerify.IsChecked == true,
            trim = TrimRom.IsOn,
            ips = _ipsPath,
        }, progress: true);
    }

    private async void Dump_Click(object sender, RoutedEventArgs e)
    {
        if (_header is null)
        {
            await Message("Read ROM", "Refresh List first to read the cartridge header.");
            return;
        }
        var path = await PickSave(Str(_header, "title").Trim(), "GBA ROM", ".gba");
        if (path is null) return;
        await Run("Backing up game", "dump_rom",
            new { path, size = _header["rom_size"]!.GetValue<long>(), confirm = ConfirmChunks.IsChecked == true }, progress: true);
    }

    private async Task<string?> RequireSaveType(string op)
    {
        if (_header is null)
        {
            await Message(op, "Refresh List first to read the cartridge header.");
            return null;
        }
        if (EffectiveSaveType() is { } t) return t;
        await Message(op, $"Game code '{Str(_header, "code")}' is not in the built-in database, so the saver type is unknown. " +
                          "Open the game's ROM in the Output List to detect it from the ROM, or run `ezwriter-cli save-id`.");
        return null;
    }

    private async void ReadSave_Click(object sender, RoutedEventArgs e)
    {
        if (await RequireSaveType("BAK Saver") is not { } type) return;
        var path = await PickSave(Str(_header!, "title").Trim(), "GBA save", ".sav");
        if (path is null) return;
        await Run("Backing up game save", "read_save",
            new { path, save_type = type, confirm = ConfirmChunks.IsChecked == true }, progress: true);
    }

    private async void WriteSave_Click(object sender, RoutedEventArgs e)
    {
        if (await RequireSaveType("Write Saver") is not { } type) return;
        if ((await PickOpen(false, ".sav", ".bin")).FirstOrDefault() is not { } path) return;
        if (!await Confirm("Write saver?", $"Overwrite the {type} save on {Str(_header!, "title")} with\n{path}", "Write"))
            return;
        await Run("Writing ROM save", "write_save", new { path, save_type = type }, progress: true);
    }

    private async void RomCheck_Click(object sender, RoutedEventArgs e)
    {
        if (!await Confirm("Warning", "ROM Check will DESTROY all ROMs on the cart: it writes a 32 MB test pattern and reads it back.", "Check ROM"))
            return;
        await Run("Checking ROM", "rom_check", new { size_mb = 32 }, progress: true);
    }

    private async void RamCheck_Click(object sender, RoutedEventArgs e)
    {
        if (!await Confirm("Warning", "RAM Check will DESTROY the save on the cart.", "Check RAM")) return;
        await Run("Checking RAM", "ram_check", new { mode = "check" }, progress: true);
    }

    private async void BatteryWrite_Click(object sender, RoutedEventArgs e)
    {
        if (!await Confirm("Battery Check", "Writes test data over the save on the cart. Then remove the cart, wait, reinsert and run Check Data.", "Write Data"))
            return;
        await Run("Writing battery test data", "ram_check", new { mode = "battery_write" }, progress: true);
    }

    private async void BatteryCheck_Click(object sender, RoutedEventArgs e) =>
        await Run("Checking battery data", "ram_check", new { mode = "battery_check" }, progress: true);

    // ---- NES/PCE/GBC/GB ROM Support ----

    private async void EmuAdd_Click(object sender, RoutedEventArgs e)
    {
        foreach (var p in await PickOpen(true, ".gb", ".gbc", ".nes", ".pce")) _emuRoms.Add(p);
    }

    private void EmuRemove_Click(object sender, RoutedEventArgs e)
    {
        if (EmuList.SelectedItem is string s) _emuRoms.Remove(s);
    }

    /// Builds the emulator image and returns its path, or null.
    private async Task<string?> BuildEmuImage(string? dest)
    {
        if (_emuRoms.Count == 0)
        {
            await Message("NES/PCE/GBC/GB", "Add ROMs first.");
            return null;
        }
        var kinds = _emuRoms.Select(p => Path.GetExtension(p).ToLowerInvariant()).Distinct().ToList();
        if (kinds.Contains(".pce"))
        {
            await Message("NES/PCE/GBC/GB", "PC Engine (PCEAdvance) images are not supported yet.");
            return null;
        }
        if (kinds.Contains(".nes"))
        {
            if (kinds.Count > 1)
            {
                await Message("NES/PCE/GBC/GB", "Mixing NES and Game Boy ROMs in one image is not possible.");
                return null;
            }
            var loader = FindLoader("pocketnes.gba") ?? (await PickOpen(false, ".gba")).FirstOrDefault();
            if (loader is null) return null;
            dest ??= Path.ChangeExtension(_emuRoms[0], ".pocketnes.gba");
            var r = await Run("Building PocketNES image", "wrap_nes", new { loader, roms = _emuRoms.ToList(), @out = dest });
            return r is null ? null : dest;
        }
        if (_emuRoms.Count > 1) Log("Goomba image holds one game here; using the first ROM.");
        var w = await Run("Wrapping with Goomba", "rom_inspect", new { path = _emuRoms[0] });
        if (w is null) return null;
        var built = Str(w, "source");
        if (dest is not null && !string.Equals(dest, built, StringComparison.OrdinalIgnoreCase)) File.Copy(built, dest, true);
        return dest ?? built;
    }

    private static string? FindLoader(string name) =>
        new[] { Path.Combine(AppContext.BaseDirectory, name), Path.Combine(AppContext.BaseDirectory, "Sysbin", name) }
            .FirstOrDefault(File.Exists);

    private async void EmuAddToCart_Click(object sender, RoutedEventArgs e)
    {
        if (await BuildEmuImage(null) is { } img) await AddRom(img);
    }

    private async void EmuSave_Click(object sender, RoutedEventArgs e)
    {
        var dest = await PickSave(Path.GetFileNameWithoutExtension(_emuRoms.FirstOrDefault() ?? "emu"), "GBA ROM", ".gba");
        if (dest is not null && await BuildEmuImage(dest) is { } img) Log($"Saved {img}");
    }
}
