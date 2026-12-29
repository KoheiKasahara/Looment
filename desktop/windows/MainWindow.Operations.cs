using System.Diagnostics;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using Microsoft.Win32;

namespace Looment.Desktop;

public partial class MainWindow
{
    private readonly ExportNotifier _exportNotifier = new();
    private bool _syncingNotifyToggle;
    private string _aspectOption1 = "Portrait1080p";
    private string _aspectOption2 = "Square1080p";

    internal Func<string?>? ChoosePhotosExportFolder { private get; init; }
    internal Func<string, string?>? ChooseCoverOutputFile { private get; init; }
    internal Action<string, string, bool>? NotifyExportComplete { private get; init; }

    // -------------------------------------------------------------------------
    // 1. BATCH COPY SELECTED PHOTOS TO A FOLDER
    // -------------------------------------------------------------------------

    private async void ExportSelectedPhotos(object sender, RoutedEventArgs args)
    {
        if (_view?.Plan is not { SlotCount: > 0, BlockingNotices: 0 } plan || (_job?.Running ?? false))
        {
            return;
        }
        await RunAsync(async () =>
        {
            string? folder = ChoosePhotosExportFolder is not null
                ? ChoosePhotosExportFolder()
                : ShowPhotosExportFolderDialog();
            if (string.IsNullOrWhiteSpace(folder))
            {
                return;
            }
            PhotosExportReply result = await CallAsync<PhotosExportReply>("export_photos", new
            {
                project_id = plan.Project,
                expected_revision = plan.Revision,
                output_directory = folder
            });
            ShowStatus($"選ばれた {result.Copied:N0} 件の写真・動画をコピーしました（元のファイルは変更していません）。");
            if (ChoosePhotosExportFolder is null && !_closing)
            {
                MessageBoxResult open = RunNativeDialog(() => ThemedDialog.Ask(
                    this,
                    "写真のまとめ書き出しが完了しました",
                    $"選ばれた {result.Copied:N0} 件を保存先フォルダーへコピーしました。",
                    [$"保存先：{folder}",
                     "再生順の番号付きファイル名でコピーしました（元のファイルは読み取り専用のまま保護されています）。"],
                    "success",
                    [new("閉じる", MessageBoxResult.No, "GhostButton"),
                     new("フォルダーを開く", MessageBoxResult.Yes, "Primary")],
                    cancelResult: MessageBoxResult.No, focusResult: MessageBoxResult.Yes));
                if (open == MessageBoxResult.Yes)
                {
                    OpenDirectoryInExplorer(folder);
                }
            }
        });
    }

    private string? ShowPhotosExportFolderDialog()
    {
        OpenFolderDialog dialog = new()
        {
            Title = "選ばれた写真のコピー先フォルダーを選択（元の写真フォルダー以外）",
            InitialDirectory = ExportDialogDirectory ?? "",
            Multiselect = false
        };
        return RunNativeDialog(() => dialog.ShowDialog(this)) == true ? dialog.FolderName : null;
    }

    private void OpenDirectoryInExplorer(string directory)
    {
        if (string.IsNullOrWhiteSpace(directory) || !Directory.Exists(directory))
        {
            return;
        }
        try
        {
            StartShell(new ProcessStartInfo
            {
                FileName = "explorer.exe",
                Arguments = $"\"{directory}\"",
                UseShellExecute = true
            });
        }
        catch (Exception error) when (error is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            ShowStatus("フォルダーを開けませんでした。エクスプローラーから直接開いてください。", warning: true);
        }
    }

    // -------------------------------------------------------------------------
    // 2. SAVE COVER / THUMBNAIL IMAGE (JPEG / PNG)
    // -------------------------------------------------------------------------

    private sealed record CoverExportChoice(
        string Mode, int? Slot, string Title, string Subtitle, string Theme);

    private async void ExportCoverImage(object sender, RoutedEventArgs args)
    {
        if (!await ConfirmApplyUnsavedVideoEditsAsync("サムネイル画像を保存"))
        {
            return;
        }
        if (_view?.Plan is not { SlotCount: > 0, BlockingNotices: 0 } plan || (_job?.Running ?? false))
        {
            return;
        }
        ProjectSettings settings = _view.Project.Settings;
        SelectionSlot? selectedSlot = CurrentSlot();
        int? preferredPhotoSlot = selectedSlot is { IsVideo: false }
            ? selectedSlot.Slot
            : _slots.FirstOrDefault(s => !s.IsVideo)?.Slot;
        CoverExportChoice? choice = ShowCoverExportDialog(settings, preferredPhotoSlot);
        if (choice is null)
        {
            return;
        }
        string defaultName = DefaultCoverFileName(settings.Name);
        string? destination = ChooseCoverOutputFile is not null
            ? ChooseCoverOutputFile(defaultName)
            : ShowCoverSaveFileDialog(defaultName);
        if (string.IsNullOrWhiteSpace(destination))
        {
            return;
        }
        await RunAsync(async () =>
        {
            CoverExportReply result = await CallAsync<CoverExportReply>("export_cover", new
            {
                project_id = plan.Project,
                expected_revision = plan.Revision,
                output_path = destination,
                mode = choice.Mode,
                slot = choice.Slot,
                title = string.IsNullOrWhiteSpace(choice.Title) ? null : choice.Title.Trim(),
                // An empty subtitle is sent as-is: null would make the host
                // fall back to the opening slide's subtitle.
                subtitle = choice.Subtitle.Trim(),
                theme = choice.Mode == "opening_slide" ? choice.Theme : null
            });
            string fmt = result.Format == "png" ? "PNG" : "JPEG";
            ShowStatus($"サムネイル画像（{result.Width}×{result.Height}・{fmt}）を保存しました：{Path.GetFileName(destination)}");
            if (ChooseCoverOutputFile is null && !_closing)
            {
                MessageBoxResult open = RunNativeDialog(() => ThemedDialog.Ask(
                    this,
                    "サムネイル画像を保存しました",
                    $"カバー画像（{result.Width}×{result.Height}・{fmt}）を書き出しました。",
                    [$"保存先：{destination}"],
                    "success",
                    [new("閉じる", MessageBoxResult.No, "GhostButton"),
                     new("フォルダーを開く", MessageBoxResult.Yes, "Primary")],
                    cancelResult: MessageBoxResult.No, focusResult: MessageBoxResult.Yes));
                if (open == MessageBoxResult.Yes)
                {
                    SelectFileInExplorer(destination);
                }
            }
        });
    }

    internal static string DefaultCoverFileName(string? projectName)
    {
        if (string.IsNullOrWhiteSpace(projectName))
        {
            return "Looment_cover.jpg";
        }
        char[] invalid = Path.GetInvalidFileNameChars();
        string cleaned = new string(projectName.Trim().Select(ch => invalid.Contains(ch) ? '_' : ch).ToArray()).Trim(' ', '.');
        return string.IsNullOrEmpty(cleaned) ? "Looment_cover.jpg" : $"{cleaned}_cover.jpg";
    }

    private string? ShowCoverSaveFileDialog(string defaultFileName)
    {
        SaveFileDialog dialog = new()
        {
            Title = "サムネイル画像（カバー画像）の保存先を選択",
            InitialDirectory = ExportDialogDirectory ?? "",
            AddExtension = true,
            DefaultExt = ".jpg",
            Filter = "JPEG 画像 (*.jpg)|*.jpg|PNG 画像 (*.png)|*.png",
            FileName = defaultFileName,
            OverwritePrompt = false,
            CheckPathExists = true,
            ValidateNames = true,
            RestoreDirectory = true,
            DereferenceLinks = false
        };
        if (RunNativeDialog(() => dialog.ShowDialog(this)) != true)
        {
            return null;
        }
        return AvailableExportPath(dialog.FileName);
    }

    private CoverExportChoice? ShowCoverExportDialog(ProjectSettings settings, int? preferredSlot)
    {
        var dialog = new Window
        {
            Owner = this,
            Title = "サムネイル画像（カバー画像）を保存",
            Width = 480,
            SizeToContent = SizeToContent.Height,
            ResizeMode = ResizeMode.NoResize,
            WindowStartupLocation = WindowStartupLocation.CenterOwner,
            ShowInTaskbar = false,
            Background = (Brush)FindResource("Paper"),
            FontFamily = FontFamily,
            FontSize = FontSize,
            Language = Language,
            UseLayoutRounding = true
        };
        WindowTheme.Apply(dialog);

        var modeCombo = new ComboBox { Margin = new Thickness(0, 4, 0, 10) };
        string slotLabel = preferredSlot is int s ? $"（{s + 1:00} 番目の写真）" : "（代表写真）";
        modeCombo.Items.Add($"選択中の写真＋タイトル文字 {slotLabel}");
        modeCombo.Items.Add("オープニングスライド（タイトル画面）");
        modeCombo.Items.Add($"選択中の写真のみ（文字なし） {slotLabel}");
        modeCombo.SelectedIndex = settings.OpeningSlide is not null ? 1 : 0;

        var titleBox = new TextBox
        {
            // MaxLength limits only typing, so clip the default (the project
            // name may be up to 120 characters) to the protocol's limit.
            Text = TextLimits.Clip(settings.OpeningSlide?.Title ?? settings.Name, TextLimits.SlideTitle),
            MaxLength = TextLimits.SlideTitle,
            Margin = new Thickness(0, 4, 0, 8)
        };
        var subtitleBox = new TextBox
        {
            Text = TextLimits.Clip(settings.OpeningSlide?.Subtitle ?? settings.PeriodLabel, TextLimits.SlideSubtitle),
            MaxLength = TextLimits.SlideSubtitle,
            Margin = new Thickness(0, 4, 0, 8)
        };
        var themeCombo = new ComboBox { Margin = new Thickness(0, 4, 0, 8) };
        themeCombo.Items.Add("ダーク（落ち着いた黒）");
        themeCombo.Items.Add("あたたか（クリーム）");
        themeCombo.Items.Add("フォレスト（深緑）");
        themeCombo.Items.Add("写真のぼかし（代表写真）");
        themeCombo.SelectedIndex = ThemeIndexFromCode(settings.OpeningSlide?.Theme ?? "Dark");

        var textPanel = new StackPanel();
        textPanel.Children.Add(new TextBlock { Text = "タイトル文字", Style = (Style)FindResource("Caption"), FontWeight = FontWeights.SemiBold });
        textPanel.Children.Add(titleBox);
        textPanel.Children.Add(new TextBlock { Text = "サブタイトル（任意）", Style = (Style)FindResource("Caption"), FontWeight = FontWeights.SemiBold });
        textPanel.Children.Add(subtitleBox);

        var themePanel = new StackPanel();
        themePanel.Children.Add(new TextBlock { Text = "スライドの背景テーマ", Style = (Style)FindResource("Caption"), FontWeight = FontWeights.SemiBold });
        themePanel.Children.Add(themeCombo);

        void SyncVisibility()
        {
            textPanel.Visibility = modeCombo.SelectedIndex == 2 ? Visibility.Collapsed : Visibility.Visible;
            themePanel.Visibility = modeCombo.SelectedIndex == 1 ? Visibility.Visible : Visibility.Collapsed;
        }
        modeCombo.SelectionChanged += (_, _) => SyncVisibility();
        SyncVisibility();

        var cancel = new Button { Content = "キャンセル", IsCancel = true, Style = (Style)FindResource(typeof(Button)) };
        var ok = new Button { Content = "保存先を選ぶ…", IsDefault = true, Style = (Style)FindResource("Primary") };
        cancel.Click += (_, _) => dialog.DialogResult = false;
        ok.Click += (_, _) => dialog.DialogResult = true;

        dialog.Content = new StackPanel
        {
            Margin = new Thickness(22, 18, 22, 18),
            Children =
            {
                new TextBlock
                {
                    Text = $"SNS 投稿やフォルダー表紙用のカバー画像を {Labels.OutputWithRatio(settings.Output)} で書き出します。",
                    Style = (Style)FindResource("Body"), Foreground = (Brush)FindResource("Ink"),
                    Margin = new Thickness(0, 0, 0, 10)
                },
                new TextBlock { Text = "書き出す内容", Style = (Style)FindResource("Caption"), FontWeight = FontWeights.SemiBold },
                modeCombo,
                textPanel,
                themePanel,
                new WrapPanel
                {
                    Margin = new Thickness(0, 12, 0, 0),
                    HorizontalAlignment = HorizontalAlignment.Right,
                    Children = { cancel, ok }
                }
            }
        };

        if (RunNativeDialog(dialog.ShowDialog) != true)
        {
            return null;
        }
        string mode = modeCombo.SelectedIndex switch
        {
            1 => "opening_slide",
            2 => "photo_only",
            _ => "photo_with_title"
        };
        return new CoverExportChoice(
            mode,
            preferredSlot,
            titleBox.Text.Trim(),
            subtitleBox.Text.Trim(),
            ThemeCodeFromIndex(themeCombo.SelectedIndex));
    }

    private void SelectFileInExplorer(string filePath)
    {
        if (string.IsNullOrWhiteSpace(filePath) || !File.Exists(filePath))
        {
            return;
        }
        try
        {
            StartShell(new ProcessStartInfo
            {
                FileName = "explorer.exe",
                Arguments = $"/select,\"{filePath}\"",
                UseShellExecute = true
            });
        }
        catch (Exception error) when (error is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            ShowStatus("フォルダーを開けませんでした。", warning: true);
        }
    }

    // -------------------------------------------------------------------------
    // 3. ENHANCED & ONE-CLICK ASPECT RATIO DUPLICATION
    // -------------------------------------------------------------------------

    private sealed record DuplicateProjectChoice(string Name, bool IncludePlan, string Output);

    private DuplicateProjectChoice? ShowDuplicateProjectDialog(ProjectInfo selected)
    {
        var dialog = new Window
        {
            Owner = this,
            Title = "プロジェクトの複製",
            Width = 470,
            SizeToContent = SizeToContent.Height,
            ResizeMode = ResizeMode.NoResize,
            WindowStartupLocation = WindowStartupLocation.CenterOwner,
            ShowInTaskbar = false,
            Background = (Brush)FindResource("Paper"),
            FontFamily = FontFamily,
            FontSize = FontSize,
            Language = Language,
            UseLayoutRounding = true
        };
        WindowTheme.Apply(dialog);

        // Generated names are clipped so the suffix stays within the limit.
        string DefaultName(string output) => output != selected.Settings.Output
            ? TextLimits.WithSuffix(selected.Name, $"（{Labels.OutputWithRatio(output)}）", TextLimits.ProjectName)
            : TextLimits.WithSuffix(selected.Name, " のコピー", TextLimits.ProjectName);
        var nameBox = new TextBox
        {
            Text = DefaultName(selected.Settings.Output),
            MaxLength = TextLimits.ProjectName,
            Margin = new Thickness(0, 4, 0, 10)
        };
        var includePlanCheck = new CheckBox
        {
            Content = "選別結果・編集（写真構成・順番・キャプション・区切り等）も一緒に複製する",
            IsChecked = true,
            Margin = new Thickness(0, 0, 0, 10)
        };
        var outputCombo = new ComboBox { Margin = new Thickness(0, 4, 0, 4) };
        outputCombo.Items.Add("横長（テレビ・PC向け　16:9）");
        outputCombo.Items.Add("縦長（スマホ向け　9:16）");
        outputCombo.Items.Add("正方形（SNS向け　1:1）");
        outputCombo.SelectedIndex = selected.Settings.Output switch
        {
            "Portrait1080p" => 1,
            "Square1080p" => 2,
            _ => 0
        };
        bool userEditedName = false;
        nameBox.TextChanged += (_, _) =>
        {
            if (dialog.IsLoaded)
            {
                userEditedName = true;
            }
        };
        outputCombo.SelectionChanged += (_, _) =>
        {
            if (userEditedName || !dialog.IsLoaded)
            {
                return;
            }
            string chosen = outputCombo.SelectedIndex switch
            {
                1 => "Portrait1080p",
                2 => "Square1080p",
                _ => "Landscape1080p"
            };
            nameBox.Text = DefaultName(chosen);
            userEditedName = false;
        };

        var cancel = new Button { Content = "キャンセル", IsCancel = true, Style = (Style)FindResource(typeof(Button)) };
        var ok = new Button { Content = "複製を作成", IsDefault = true, Style = (Style)FindResource("Primary") };
        cancel.Click += (_, _) => dialog.DialogResult = false;
        ok.Click += (_, _) =>
        {
            if (!string.IsNullOrWhiteSpace(nameBox.Text))
            {
                dialog.DialogResult = true;
            }
        };
        dialog.Loaded += (_, _) =>
        {
            nameBox.Focus();
            nameBox.SelectAll();
        };

        dialog.Content = new StackPanel
        {
            Margin = new Thickness(22, 18, 22, 18),
            Children =
            {
                new TextBlock
                {
                    Text = $"「{selected.Name}」を複製して新しいプロジェクトを作成します。",
                    Style = (Style)FindResource("Body"), Foreground = (Brush)FindResource("Ink"),
                    Margin = new Thickness(0, 0, 0, 8)
                },
                new TextBlock { Text = "新しいプロジェクト名", Style = (Style)FindResource("Caption"), FontWeight = FontWeights.SemiBold },
                nameBox,
                includePlanCheck,
                new TextBlock { Text = "複製先の動画の向き（アスペクト比）", Style = (Style)FindResource("Caption"), FontWeight = FontWeights.SemiBold },
                outputCombo,
                new WrapPanel
                {
                    Margin = new Thickness(0, 14, 0, 0),
                    HorizontalAlignment = HorizontalAlignment.Right,
                    Children = { cancel, ok }
                }
            }
        };

        if (RunNativeDialog(dialog.ShowDialog) != true)
        {
            return null;
        }
        string output = outputCombo.SelectedIndex switch
        {
            1 => "Portrait1080p",
            2 => "Square1080p",
            _ => "Landscape1080p"
        };
        return new DuplicateProjectChoice(nameBox.Text.Trim(), includePlanCheck.IsChecked == true, output);
    }

    private void UpdateAspectDuplicateButtons(bool enabled)
    {
        if (DuplicateAspect1Button is null || DuplicateAspect2Button is null)
        {
            return;
        }
        string current = _view?.Project.Settings.Output ?? "Landscape1080p";
        (_aspectOption1, _aspectOption2) = current switch
        {
            "Portrait1080p" => ("Landscape1080p", "Square1080p"),
            "Square1080p" => ("Landscape1080p", "Portrait1080p"),
            _ => ("Portrait1080p", "Square1080p")
        };
        DuplicateAspect1Button.Content = $"{Labels.OutputWithRatio(_aspectOption1)} で複製";
        DuplicateAspect2Button.Content = $"{Labels.OutputWithRatio(_aspectOption2)} で複製";
        DuplicateAspect1Button.IsEnabled = enabled;
        DuplicateAspect2Button.IsEnabled = enabled;
    }

    private async void DuplicateAspect1Clicked(object sender, RoutedEventArgs args) =>
        await DuplicateToAspectRatioAsync(_aspectOption1);

    private async void DuplicateAspect2Clicked(object sender, RoutedEventArgs args) =>
        await DuplicateToAspectRatioAsync(_aspectOption2);

    private async Task DuplicateToAspectRatioAsync(string targetOutput)
    {
        if (!await ConfirmApplyUnsavedVideoEditsAsync("別アスペクト比へ複製"))
        {
            return;
        }
        if (_view?.Project is not { } current || (_job?.Running ?? false))
        {
            return;
        }
        string ratioLabel = Labels.OutputWithRatio(targetOutput);
        string copyName = TextLimits.WithSuffix(current.Settings.Name, $"（{ratioLabel}）", TextLimits.ProjectName);
        await RunAsync(async () =>
        {
            ProjectView duplicated = await CallAsync<ProjectView>("project_duplicate", new
            {
                project_id = current.Project,
                name = copyName,
                include_plan = true,
                output = targetOutput
            });
            bool musicCopied = _preferences.CopyProjectMusic(current.Project, duplicated.Project.Project);
            await LoadProjectsAsync(null);
            SetProject(duplicated);
            if (_view?.Plan is not null)
            {
                await LoadSlotsAsync(null, resetPager: true);
            }
            string message = $"同じ写真構成・編集のまま「{duplicated.Project.Settings.Name}」を作成して開きました！そのままプレビュー・書き出しできます。";
            ShowStatus(musicCopied ? message : message + "（BGM 設定のコピーには失敗しました）", warning: !musicCopied);
        });
    }

    // -------------------------------------------------------------------------
    // 4. EXPORT COMPLETION NOTIFICATION & PREFERENCE
    // -------------------------------------------------------------------------

    private void SyncNotifyPreferenceUi(bool enabled)
    {
        _syncingNotifyToggle = true;
        try
        {
            if (NotifyExportCheck is not null)
            {
                NotifyExportCheck.IsChecked = enabled;
            }
        }
        finally
        {
            _syncingNotifyToggle = false;
        }
    }

    private void NotifyExportToggled(object sender, RoutedEventArgs args)
    {
        if (!_loaded || _syncingNotifyToggle)
        {
            return;
        }
        bool enabled = NotifyExportCheck?.IsChecked == true;
        _preferences.SaveNotifyOnExportComplete(enabled);
    }

    private void NotifyExportFinished(JobInfo job)
    {
        if (job.Kind != "export" || !_preferences.ShouldNotifyOnExportComplete())
        {
            return;
        }
        bool warning = job.State != "succeeded";
        string projectName = _view?.Project.Settings.Name ?? "ムービー";
        string title = warning ? "動画の書き出しが止まりました" : "動画（MP4）が完成しました";
        string message = warning
            ? (job.Code is not null ? Labels.Error(job.Code) : "書き出しが完了しませんでした。")
            : $"「{projectName}」の書き出しが完了しました。";
        if (NotifyExportComplete is not null)
        {
            NotifyExportComplete(title, message, warning);
        }
        else
        {
            _exportNotifier.Notify(this, title, message, warning);
        }
    }

    // -------------------------------------------------------------------------
    // 5. PROJECT SETTINGS TEMPLATE (DEFAULT FOR NEW PROJECTS)
    // -------------------------------------------------------------------------

    private SavedProjectMusic? CurrentSavedMusicSnapshot()
    {
        if (_music is null)
        {
            return null;
        }
        var tracks = new List<string> { _music };
        tracks.AddRange(_extraMusic.Select(track => track.Path));
        uint startMs = ReadMusicStartMs() ?? 0;
        ushort volume = (ushort)Math.Clamp((int)Math.Round(MusicVolumeSlider?.Value ?? 100), 10, 200);
        uint crossfadeMs = SelectedMusicCrossfadeMs();
        return new SavedProjectMusic(tracks, startMs, volume, MusicLoopCheck?.IsChecked == true, crossfadeMs);
    }

    private async Task<ProjectView> ApplyDefaultTemplateAsync(ProjectView created)
    {
        SavedProjectTemplate? template = _preferences.GetDefaultTemplate();
        if (template is null)
        {
            return created;
        }
        ProjectSettings updated = template.ApplyTo(created.Project.Settings);
        ProjectView result = created;
        if (updated != created.Project.Settings)
        {
            result = await CallAsync<ProjectView>("project_settings", new
            {
                project_id = created.Project.Project,
                expected_revision = created.Project.Revision,
                settings = updated
            });
        }
        if (template.Music is { Tracks.Count: > 0 } music)
        {
            _preferences.SaveProjectMusic(result.Project.Project, music with { Tracks = [.. music.Tracks] });
        }
        return result;
    }

    private async void SaveCurrentAsDefaultTemplate(object sender, RoutedEventArgs args)
    {
        if (!await ConfirmApplyUnsavedVideoEditsAsync("既定テンプレートとして保存"))
        {
            return;
        }
        if (_view?.Project.Settings is not { } settings)
        {
            return;
        }
        SavedProjectTemplate template = SavedProjectTemplate.From(settings, CurrentSavedMusicSnapshot());
        if (_preferences.SaveDefaultTemplate(template))
        {
            UpdateDefaultTemplateUi();
            ShowStatus($"現在の演出・画質・BGM設定を新規プロジェクトの既定テンプレートとして保存しました（{template.Summary()}）。");
        }
        else
        {
            ShowStatus("既定テンプレートを保存できませんでした。", warning: true);
        }
    }

    private void ResetDefaultTemplate(object sender, RoutedEventArgs args)
    {
        if (_preferences.SaveDefaultTemplate(null))
        {
            UpdateDefaultTemplateUi();
            ShowStatus("新規プロジェクトの既定テンプレートを標準設定に戻しました。");
        }
        else
        {
            ShowStatus("既定テンプレートをリセットできませんでした。", warning: true);
        }
    }

    private void UpdateDefaultTemplateUi()
    {
        SavedProjectTemplate? template = _preferences.GetDefaultTemplate();
        bool hasTemplate = template is not null;
        if (DefaultTemplateStatusText is not null)
        {
            DefaultTemplateStatusText.Text = hasTemplate
                ? $"設定中：{template!.Summary()}"
                : "未設定（新規作成時は標準の初期値を使います）";
        }
        if (ResetDefaultTemplateButton is not null)
        {
            ResetDefaultTemplateButton.Visibility = hasTemplate ? Visibility.Visible : Visibility.Collapsed;
        }
        if (HomeTemplateNotice is not null)
        {
            HomeTemplateNotice.Text = hasTemplate
                ? $"既定テンプレート適用中：{template!.Summary()}"
                : "";
            HomeTemplateNotice.Visibility = hasTemplate ? Visibility.Visible : Visibility.Collapsed;
        }
    }
}
