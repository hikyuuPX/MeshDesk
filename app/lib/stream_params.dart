import 'package:flutter/material.dart';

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

    return Wrap(
      spacing: 8,
      runSpacing: 8,
      children: [
        _dropdown<int>(
          context: context,
          key: const ValueKey('stream-resolution'),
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
        _dropdown<int>(
          context: context,
          key: const ValueKey('stream-fps'),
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
        _dropdown<int>(
          context: context,
          key: const ValueKey('stream-bitrate'),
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
              ? (bitrate) => onChanged(value.copyWith(bitrateKbps: bitrate))
              : null,
        ),
        Align(
          alignment: Alignment.centerLeft,
          child: Text(
            value.summary,
            style: theme.textTheme.bodySmall,
          ),
        ),
      ],
    );
  }

  Widget _dropdown<T>({
    required BuildContext context,
    required Key key,
    required String label,
    required T value,
    required List<DropdownMenuItem<T>> items,
    required ValueChanged<T>? onChanged,
  }) {
    return SizedBox(
      width: 150,
      child: InputDecorator(
        decoration: InputDecoration(
          labelText: label,
          border: const OutlineInputBorder(),
          isDense: true,
          contentPadding:
              const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
        ),
        child: DropdownButtonHideUnderline(
          child: DropdownButton<T>(
            key: key,
            value: value,
            isExpanded: true,
            isDense: true,
            items: items,
            onChanged: onChanged == null
                ? null
                : (selected) {
                    if (selected != null) {
                      onChanged(selected);
                    }
                  },
          ),
        ),
      ),
    );
  }
}
