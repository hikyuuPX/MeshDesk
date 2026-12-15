import 'package:flutter/material.dart';

import 'theme.dart';

/// 一档分辨率预设；`width`/`height` 为 null 表示“原始”，跟随对端桌面尺寸。
class ResolutionPreset {
  const ResolutionPreset(this.label, this.width, this.height);

  final String label;
  final int? width;
  final int? height;
}

/// 串流参数：分辨率、帧率、码率。
class StreamParams {
  const StreamParams({
    this.width,
    this.height,
    this.fps = 30,
    this.bitrateKbps = 8000,
  });

  final int? width;
  final int? height;
  final int fps;
  final int bitrateKbps;

  static const List<ResolutionPreset> resolutions = [
    ResolutionPreset('原始（对端桌面）', null, null),
    ResolutionPreset('1280×720', 1280, 720),
    ResolutionPreset('1920×1080', 1920, 1080),
    ResolutionPreset('2560×1440', 2560, 1440),
  ];

  static const List<int> fpsOptions = [30, 60];
  static const List<int> bitrateOptions = [4000, 8000, 12000, 20000, 40000];

  String get resolutionLabel {
    final width = this.width;
    final height = this.height;
    if (width == null || height == null) {
      return '原始';
    }
    return '$width×$height';
  }

  String get fpsLabel => '$fps fps';

  String get bitrateLabel =>
      bitrateKbps >= 1000 ? '${bitrateKbps ~/ 1000} Mbps' : '$bitrateKbps kbps';

  String get summary => '$resolutionLabel · $fpsLabel · $bitrateLabel';

  StreamParams copyWith({
    int? width,
    int? height,
    bool clearResolution = false,
    int? fps,
    int? bitrateKbps,
  }) {
    return StreamParams(
      width: clearResolution ? null : (width ?? this.width),
      height: clearResolution ? null : (height ?? this.height),
      fps: fps ?? this.fps,
      bitrateKbps: bitrateKbps ?? this.bitrateKbps,
    );
  }
}

/// 串流参数选择面板：分辨率、帧率、码率三个下拉框。
class StreamParamsPanel extends StatelessWidget {
  const StreamParamsPanel({
    super.key,
    required this.value,
    required this.onChanged,
    this.enabled = true,
  });

  final StreamParams value;
  final ValueChanged<StreamParams> onChanged;
  final bool enabled;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final resolutionIndex = StreamParams.resolutions.indexWhere(
      (preset) => preset.width == value.width && preset.height == value.height,
    );
    final selectedResolution = resolutionIndex < 0 ? 0 : resolutionIndex;
    final selectedFps = StreamParams.fpsOptions.contains(value.fps)
        ? value.fps
        : StreamParams.fpsOptions.first;
    final selectedBitrate =
        StreamParams.bitrateOptions.contains(value.bitrateKbps)
            ? value.bitrateKbps
            : StreamParams.bitrateOptions.first;

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Row(
          children: [
            Expanded(
              child: _cell<int>(
                context: context,
                label: '分辨率',
                value: selectedResolution,
                items: [
                  for (var index = 0;
                      index < StreamParams.resolutions.length;
                      index++)
                    DropdownMenuItem<int>(
                      value: index,
                      child: Text(StreamParams.resolutions[index].label),
                    ),
                ],
                displayItems: [
                  for (final preset in StreamParams.resolutions)
                    Text(preset.width == null ? '原始' : preset.label),
                ],
                onChanged: enabled
                    ? (index) {
                        final preset = StreamParams.resolutions[index];
                        if (preset.width == null || preset.height == null) {
                          onChanged(value.copyWith(clearResolution: true));
                        } else {
                          onChanged(value.copyWith(
                            width: preset.width,
                            height: preset.height,
                          ));
                        }
                      }
                    : null,
              ),
            ),
            const SizedBox(width: 8),
            Expanded(
              child: _cell<int>(
                context: context,
                label: '帧率',
                value: selectedFps,
                items: [
                  for (final fps in StreamParams.fpsOptions)
                    DropdownMenuItem<int>(value: fps, child: Text('$fps fps')),
                ],
                onChanged: enabled
                    ? (fps) => onChanged(value.copyWith(fps: fps))
                    : null,
              ),
            ),
            const SizedBox(width: 8),
            Expanded(
              child: _cell<int>(
                context: context,
                label: '码率',
                value: selectedBitrate,
                items: [
                  for (final bitrate in StreamParams.bitrateOptions)
                    DropdownMenuItem<int>(
                      value: bitrate,
                      child: Text('${bitrate ~/ 1000} Mbps'),
                    ),
                ],
                onChanged: enabled
                    ? (bitrate) =>
                          onChanged(value.copyWith(bitrateKbps: bitrate))
                    : null,
              ),
            ),
          ],
        ),
        const SizedBox(height: 12),
        Text(value.summary, style: theme.textTheme.bodySmall),
      ],
    );
  }

  Widget _cell<T>({
    required BuildContext context,
    required String label,
    required T value,
    required List<DropdownMenuItem<T>> items,
    required ValueChanged<T>? onChanged,
    List<Widget>? displayItems,
  }) {
    final theme = Theme.of(context);
    return SoftInset(
      padding: const EdgeInsets.fromLTRB(12, 8, 8, 8),
      radius: 14,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(label, style: theme.textTheme.labelSmall?.copyWith(
            color: MeshColors.muted,
            fontWeight: FontWeight.w500,
          )),
          const SizedBox(height: 2),
          DropdownButtonHideUnderline(
            child: DropdownButton<T>(
              key: Key('stream-${label == '分辨率' ? 'resolution' : label == '帧率' ? 'fps' : 'bitrate'}'),
              value: value,
              isExpanded: true,
              isDense: true,
              iconSize: 18,
              style: theme.textTheme.titleSmall?.copyWith(
                color: MeshColors.text,
                fontWeight: FontWeight.w700,
              ),
              iconEnabledColor: MeshColors.muted,
              items: items,
              selectedItemBuilder: displayItems == null
                  ? null
                  : (context) => displayItems,
              onChanged: onChanged == null
                  ? null
                  : (selected) {
                      if (selected != null) {
                        onChanged(selected);
                      }
                    },
            ),
          ),
        ],
      ),
    );
  }
}
