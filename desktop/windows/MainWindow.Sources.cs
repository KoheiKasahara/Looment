using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using Microsoft.Win32;

namespace Momentia.Desktop;

public partial class MainWindow
{
    private LocalSourcesState? _localSources;
    private bool _personalLocal;
    private static bool CanEnroll(string? state) => state is "synthetic_test" or "personal_local";
    internal string? SourceDialogDirectory { private get; init; }

    private async Task<LocalSourcesState> LocalSourceStateAsync()
    {
        try
        {
            LocalSourcesState state = await CallAsync<LocalSourcesState>("local_sources_get", new { });
            if (state.State == "privacy_gate_pending" && state.SourceId is null ||
                CanEnroll(state.State) && (state.SourceId is null || IsSourceUuid(state.SourceId)))
            {
                return state;
            }
            throw new HostFault("protocol_error");
        }
        catch (HostFault fault) when (fault.Code is "unknown_operation" or "invalid_command")
        {
            // Older hosts can still show the built-in demo source.
            return new LocalSourcesState("privacy_gate_pending", null);
        }
    }

    private void UpdateLocalSourceControls(bool active)
    {
        bool choosing = active && CanEnroll(_localSources?.State) && _view is not null;
        var selected = SourcesList.SelectedItem as SourceRow;
        AddLocalSourceButton.IsEnabled = choosing && _localSources?.SourceId is null;
        ReconnectLocalSourceButton.IsEnabled = choosing && selected is { MetadataOnly: true };
        ScanButton.Content = selected is { MetadataOnly: true } ? "メタデータを走査" : "索引を更新";
        LocalSourceGuidance.Text = _localSources switch
        {
            null => "ホストに接続すると登録の可否を確認できます。",
            { State: "privacy_gate_pending" } => "個人フォルダーの登録は無効です。合成デモの索引を利用できます。",
            { State: "personal_local" } when _view is null => "フォルダーを登録するにはプロジェクトを開いてください。",
            { State: "personal_local" } => "写真が入ったローカルフォルダーを登録できます。",
            _ when _view is null => "試験用フォルダーを登録するには、合成プロジェクトを開いてください。",
            _ => "許可された合成フォルダーのメタデータを登録・再接続できます。"
        };
    }

    private async void AddLocalSource(object sender, RoutedEventArgs args) => await ChooseLocalSourceAsync(null);

    private async void ReconnectLocalSource(object sender, RoutedEventArgs args)
    {
        if (SourcesList.SelectedItem is SourceRow { MetadataOnly: true } selected)
        {
            await ChooseLocalSourceAsync(selected.SourceId);
        }
    }

    private async Task ChooseLocalSourceAsync(string? sourceId)
    {
        if (!_ready || _busy || _closing || _view is null ||
            _localSources is not { } state || !CanEnroll(state.State) || state.SourceId != sourceId)
        {
            return;
        }
        bool reconnecting = sourceId is not null;
        await RunAsync(async () =>
        {
            string? directory = state.State == "personal_local"
                ? EnterPersonalSource(reconnecting)
                : ChooseSyntheticSource(reconnecting);
            if (directory is null)
            {
                ShowStatus("フォルダー選択を取り消しました。");
                return;
            }
            LocalSourceProposal proposal = await CallAsync<LocalSourceProposal>("local_source_prepare",
                new { directory, reconnect_source_id = sourceId });
            string expected = reconnecting ? "reconnect" : "register";
            if (proposal.Intent != expected || !IsSourceUuid(proposal.ConfirmationId) ||
                proposal.DisplayName.Length is < 1 or > 260 ||
                proposal.DisplayName.IndexOfAny(['\\', '/', '\r', '\n', '\0']) >= 0)
            {
                throw new HostFault("protocol_error");
            }
            string kind = state.State == "synthetic_test" ? "合成フォルダー" : "フォルダー";
            string title = reconnecting ? $"{kind}の再接続" : $"{kind}の登録";
            string message = $"「{proposal.DisplayName}」を保存元に{(reconnecting ? "再接続" : "登録")}します。\n"
                + "索引に記録する内容はファイル名、形式、属性です。走査は保存元画面から開始できます。";
            if (RunNativeDialog(() => MessageBox.Show(this, message, title, MessageBoxButton.OKCancel,
                    MessageBoxImage.Information, MessageBoxResult.Cancel)) != MessageBoxResult.OK || _closing)
            {
                ShowStatus("保存元の操作を取り消しました。");
                return;
            }

            LocalSourceResult result = await CallAsync<LocalSourceResult>("local_source_confirm",
                new { proposal.ConfirmationId });
            if (!IsSourceUuid(result.SourceId) || sourceId is not null && sourceId != result.SourceId)
            {
                throw new HostFault("protocol_error");
            }
            await LoadSourcesAsync(null, preferSource: result.SourceId);
            if (_localSources?.SourceId != result.SourceId)
            {
                throw new HostFault("protocol_error");
            }
            ShowStatus(reconnecting ? "保存元を再接続しました。メタデータを走査できます。"
                : "保存元を登録しました。メタデータを走査できます。");
        });
    }

    private string? ChooseSyntheticSource(bool reconnecting)
    {
        var dialog = new OpenFolderDialog
        {
            Title = reconnecting ? "再接続する合成フォルダーを選択" : "登録する合成フォルダーを選択",
            InitialDirectory = SourceDialogDirectory ?? "",
            Multiselect = false
        };
        return RunNativeDialog(() => dialog.ShowDialog(this)) == true ? dialog.FolderName : null;
    }

    private string? EnterPersonalSource(bool reconnecting)
    {
        var dialog = new Window
        {
            Owner = this, Title = reconnecting ? "写真フォルダーの再接続" : "写真フォルダーを追加",
            Width = 520, SizeToContent = SizeToContent.Height, ResizeMode = ResizeMode.NoResize,
            WindowStartupLocation = WindowStartupLocation.CenterOwner, ShowInTaskbar = false,
            FontFamily = FontFamily, FontSize = FontSize, Language = Language
        };
        var path = new TextBox { Margin = new Thickness(0, 8, 0, 12), MaxLength = 32767 };
        AutomationProperties.SetName(path, "写真フォルダーのパス");
        var cancel = new Button { Content = "取り消す", IsCancel = true };
        var next = new Button { Content = "確認へ", IsDefault = true, IsEnabled = false };
        path.TextChanged += (_, _) => next.IsEnabled = !string.IsNullOrWhiteSpace(path.Text);
        next.Click += (_, _) => dialog.DialogResult = true;
        dialog.Loaded += (_, _) => path.Focus();
        dialog.Content = new StackPanel
        {
            Margin = new Thickness(20),
            Children =
            {
                new TextBlock { Text = "写真フォルダーの絶対パスを入力してください。" }, path,
                new WrapPanel { HorizontalAlignment = HorizontalAlignment.Right, Children = { cancel, next } }
            }
        };
        return RunNativeDialog(dialog.ShowDialog) == true ? path.Text.Trim() : null;
    }

    private static bool IsSourceUuid(string value) => Guid.TryParseExact(value, "D", out _);
}
