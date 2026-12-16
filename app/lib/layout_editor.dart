import 'dart:math' as math;

import 'package:flutter/material.dart';

import 'api.dart';
import 'theme.dart';

/// 屏幕布局编辑器：在画布上直接拖动屏幕块调整每台设备（可多块屏）的相对位置。
///
/// 屏幕块靠近其他屏幕边缘时会自动吸附对齐；坐标仍以像素为单位保存到布局。
class LayoutEditorDialog extends StatefulWidget {
  const LayoutEditorDialog({
    super.key,
    required this.layout,
    required this.localId,
    required this.localName,
    required this.desktopSize,
    required this.devices,
    this.api,
  });

  final List<LayoutRect> layout;
  final String localId;
  final String localName;
  final List<int> desktopSize;
  final List<PeerInfo> devices;

  /// 提供后显示「识别本机屏幕」，用系统真实的屏幕位置/尺寸替换本机屏幕块。
  final MeshDeskApi? api;

  @override
  State<LayoutEditorDialog> createState() => _LayoutEditorDialogState();
}

class _RectDraft {
  _RectDraft({
    required this.deviceId,
    required this.x,
    required this.y,
    required this.width,
    required this.height,
  });

  String deviceId;
  int x;
  int y;
  final int width;
  final int height;
}

class _LayoutEditorDialogState extends State<LayoutEditorDialog> {
  static const double _canvasHeight = 280;
  static const double _snapScreenPx = 22;

  final List<_RectDraft> _drafts = [];
  String? _error;
  int _selected = 0;

  int _worldMinX = 0;
  int _worldMinY = 0;
  int _worldMaxX = 1;
  int _worldMaxY = 1;
  double _scale = 1;

  int _dragIndex = -1;
  int _dragOriginX = 0;
  int _dragOriginY = 0;
  Offset _dragAccum = Offset.zero;

  int get _defaultWidth =>
      widget.desktopSize.isNotEmpty ? widget.desktopSize[0] : 1920;
  int get _defaultHeight =>
      widget.desktopSize.length > 1 ? widget.desktopSize[1] : 1080;

  @override
  void initState() {
    super.initState();
    for (final rect in widget.layout) {
      _drafts.add(
        _RectDraft(
          deviceId: rect.deviceId,
          x: rect.x,
          y: rect.y,
          width: rect.width,
          height: rect.height,
        ),
      );
    }
    _recalcWorld();
  }

  void _recalcWorld() {
    if (_drafts.isEmpty) {
      _worldMinX = 0;
      _worldMinY = 0;
      _worldMaxX = math.max(1, _defaultWidth * 2);
      _worldMaxY = math.max(1, _defaultHeight * 2);
      return;
    }
    final minX = _drafts.map((d) => d.x).reduce(math.min);
    final minY = _drafts.map((d) => d.y).reduce(math.min);
    final maxX = _drafts.map((d) => d.x + d.width).reduce(math.max);
    final maxY = _drafts.map((d) => d.y + d.height).reduce(math.max);
    // 画布四周各留出一整块默认屏幕的空间，保证任意屏幕都能被拖到其他屏幕的
    // 上下左右四个方向。
    final marginX = math.max(_defaultWidth, 320);
    final marginY = math.max(_defaultHeight, 240);
    _worldMinX = minX - marginX;
    _worldMinY = minY - marginY;
    _worldMaxX = maxX + marginX;
    _worldMaxY = maxY + marginY;
  }

  List<MapEntry<String, String>> _deviceOptions() {
    final labels = <String, String>{};
    labels[widget.localId] = widget.localName.isEmpty
        ? '本机'
        : '本机 · ${widget.localName}';
    for (final peer in widget.devices) {
      labels.putIfAbsent(
        peer.id,
        () =>
            '${peer.name.isEmpty ? peer.id : peer.name}${peer.paired ? '' : '（未配对）'}',
      );
    }
    for (final draft in _drafts) {
      labels.putIfAbsent(draft.deviceId, () => draft.deviceId);
    }
    return labels.entries.toList();
  }

  String _labelOf(String deviceId) {
    final options = _deviceOptions();
    for (final option in options) {
      if (option.key == deviceId) {
        return option.value;
      }
    }
    return deviceId;
  }

  void _addRect() {
    final rightEdge = _drafts.isEmpty
        ? 0
        : _drafts.map((d) => d.x + d.width).reduce(math.max);
    final top = _drafts.isEmpty
        ? 0
        : _drafts.map((d) => d.y).reduce(math.min);
    setState(() {
      _error = null;
      _drafts.add(
        _RectDraft(
          deviceId: widget.localId,
          x: rightEdge,
          y: top,
          width: _defaultWidth,
          height: _defaultHeight,
        ),
      );
      _selected = _drafts.length - 1;
      _recalcWorld();
    });
  }

  void _remove(int index) {
    setState(() {
      _drafts.removeAt(index);
      if (_selected >= _drafts.length) {
        _selected = math.max(0, _drafts.length - 1);
      }
      _dragIndex = -1;
      _error = null;
      _recalcWorld();
    });
  }

  bool _detecting = false;

  /// 用 `xrandr` 识别本机屏幕，保留对端屏幕块位置，把本机屏幕替换为真实尺寸与
  /// 相对偏移（整体锚定到原有本机区域；没有本机区域时放到对端屏幕左侧）。
  Future<void> _detectScreens() async {
    final api = widget.api;
    if (api == null || _detecting) {
      return;
    }
    setState(() {
      _detecting = true;
      _error = null;
    });
    try {
      final screens = await api.detectScreens();
      if (!mounted) {
        return;
      }
      if (screens.isEmpty) {
        setState(() => _error = '没有识别到本机屏幕（需要 X11 与 xrandr）');
        return;
      }
      final remotes = _drafts
          .where((draft) => draft.deviceId != widget.localId)
          .map(
            (draft) => _RectDraft(
              deviceId: draft.deviceId,
              x: draft.x,
              y: draft.y,
              width: draft.width,
              height: draft.height,
            ),
          )
          .toList();
      final oldLocals = _drafts
          .where((draft) => draft.deviceId == widget.localId)
          .toList();
      final minDetX = screens.map((s) => s.x).reduce(math.min);
      final minDetY = screens.map((s) => s.y).reduce(math.min);
      final maxDetX = screens.map((s) => s.x + s.width).reduce(math.max);
      final detWidth = maxDetX - minDetX;
      late final int anchorX;
      late final int anchorY;
      if (oldLocals.isNotEmpty) {
        anchorX = oldLocals.map((d) => d.x).reduce(math.min);
        anchorY = oldLocals.map((d) => d.y).reduce(math.min);
      } else if (remotes.isNotEmpty) {
        anchorX = remotes.map((d) => d.x).reduce(math.min) - detWidth;
        anchorY = remotes.map((d) => d.y).reduce(math.min);
      } else {
        anchorX = minDetX;
        anchorY = minDetY;
      }
      final locals = screens
          .map(
            (screen) => _RectDraft(
              deviceId: widget.localId,
              x: anchorX + (screen.x - minDetX),
              y: anchorY + (screen.y - minDetY),
              width: screen.width,
              height: screen.height,
            ),
          )
          .toList();
      // 若锚定后与对端屏幕重叠，就把整组本机屏幕放到对端屏幕左侧。
      var overlapsRemote = false;
      for (final local in locals) {
        for (final remote in remotes) {
          if (_draftOverlaps(local, remote)) {
            overlapsRemote = true;
            break;
          }
        }
        if (overlapsRemote) {
          break;
        }
      }
      if (overlapsRemote && remotes.isNotEmpty) {
        final shiftedX = remotes.map((d) => d.x).reduce(math.min) - detWidth;
        final shiftedY = remotes.map((d) => d.y).reduce(math.min);
        for (final local in locals) {
          local.x = shiftedX + (local.x - anchorX);
          local.y = shiftedY + (local.y - anchorY);
        }
      }
      setState(() {
        _drafts
          ..clear()
          ..addAll(locals)
          ..addAll(remotes);
        _selected = 0;
        _dragIndex = -1;
        _recalcWorld();
      });
    } on Object catch (err) {
      if (mounted) {
        setState(() => _error = '识别屏幕失败：$err');
      }
    } finally {
      if (mounted) {
        setState(() => _detecting = false);
      }
    }
  }

  static bool _draftOverlaps(_RectDraft a, _RectDraft b) {
    return a.x < b.x + b.width &&
        b.x < a.x + a.width &&
        a.y < b.y + b.height &&
        b.y < a.y + a.height;
  }

  void _startDrag(int index) {
    _selected = index;
    _dragIndex = index;
    _dragOriginX = _drafts[index].x;
    _dragOriginY = _drafts[index].y;
    _dragAccum = Offset.zero;
  }

  void _updateDrag(Offset delta) {
    if (_dragIndex < 0 || _dragIndex >= _drafts.length) {
      return;
    }
    _dragAccum += delta;
    final draft = _drafts[_dragIndex];
    var x = _dragOriginX + (_dragAccum.dx / _scale).round();
    var y = _dragOriginY + (_dragAccum.dy / _scale).round();
    x = _snapX(x, draft.width, _dragIndex);
    y = _snapY(y, draft.height, _dragIndex);
    x = x.clamp(_worldMinX, math.max(_worldMinX, _worldMaxX - draft.width));
    y = y.clamp(_worldMinY, math.max(_worldMinY, _worldMaxY - draft.height));
    if (x != draft.x || y != draft.y) {
      setState(() {
        draft.x = x;
        draft.y = y;
        _error = null;
      });
    }
  }

  int get _snapThreshold {
    final scaled = (_snapScreenPx / math.max(_scale, 0.0001)).round();
    return scaled.clamp(16, 512);
  }

  int _snapX(int x, int width, int index) {
    final threshold = _snapThreshold;
    for (var i = 0; i < _drafts.length; i++) {
      if (i == index) {
        continue;
      }
      final other = _drafts[i];
      for (final candidate in [
        other.x,
        other.x + other.width,
        other.x - width,
        other.x + other.width - width,
      ]) {
        if ((x - candidate).abs() <= threshold) {
          return candidate;
        }
      }
    }
    return x;
  }

  int _snapY(int y, int height, int index) {
    final threshold = _snapThreshold;
    for (var i = 0; i < _drafts.length; i++) {
      if (i == index) {
        continue;
      }
      final other = _drafts[i];
      for (final candidate in [
        other.y,
        other.y + other.height,
        other.y - height,
        other.y + other.height - height,
      ]) {
        if ((y - candidate).abs() <= threshold) {
          return candidate;
        }
      }
    }
    return y;
  }

  void _save() {
    if (_drafts.isEmpty) {
      setState(() => _error = '至少需要一块屏幕');
      return;
    }
    final result = <LayoutRect>[];
    for (var i = 0; i < _drafts.length; i++) {
      final draft = _drafts[i];
      if (draft.width <= 0 || draft.height <= 0) {
        setState(() => _error = '第 ${i + 1} 块屏的宽高必须大于 0');
        return;
      }
      final rect = LayoutRect(
        deviceId: draft.deviceId,
        x: draft.x,
        y: draft.y,
        width: draft.width,
        height: draft.height,
      );
      for (final previous in result) {
        if (_overlaps(previous, rect)) {
          setState(() => _error = '第 ${i + 1} 块屏与前面的屏幕重叠');
          return;
        }
      }
      result.add(rect);
    }
    Navigator.of(context).pop(result);
  }

  static bool _overlaps(LayoutRect a, LayoutRect b) {
    return a.x < b.x + b.width &&
        b.x < a.x + a.width &&
        a.y < b.y + b.height &&
        b.y < a.y + a.height;
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final dialogWidth = (MediaQuery.sizeOf(context).width - 64).clamp(320.0, 560.0);
    final dialogHeight = MediaQuery.sizeOf(context).height - 64;
    return Dialog(
      backgroundColor: Colors.transparent,
      insetPadding: const EdgeInsets.all(16),
      child: Container(
        width: dialogWidth,
        constraints: BoxConstraints(maxHeight: math.max(320, dialogHeight)),
        padding: const EdgeInsets.all(18),
        decoration: BoxDecoration(
          color: MeshColors.bg,
          borderRadius: BorderRadius.circular(20),
          boxShadow: MeshShadow.raisedLg,
        ),
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Expanded(
                    child: Text('编辑屏幕布局', style: theme.textTheme.titleLarge),
                  ),
                  SoftIconButton(
                    icon: Icons.close_rounded,
                    tooltip: '关闭',
                    size: 34,
                    onPressed: () => Navigator.of(context).pop(),
                  ),
                ],
              ),
              const SizedBox(height: 10),
              Text(
                '拖动屏幕块到想要的位置；靠近其他屏幕边缘会自动吸附对齐。鼠标从一个屏幕边缘移出，会进入相邻的屏幕。',
                style: theme.textTheme.bodySmall,
              ),
              const SizedBox(height: 12),
              _buildCanvas(context),
              const SizedBox(height: 8),
              Text(
                '选中屏幕后可以在下方更换所属设备或删除；位置由拖动决定。',
                style: theme.textTheme.bodySmall,
              ),
              const SizedBox(height: 8),
              ConstrainedBox(
                constraints: const BoxConstraints(maxHeight: 140),
                child: SingleChildScrollView(
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      if (_drafts.isEmpty)
                        Padding(
                          padding: const EdgeInsets.symmetric(vertical: 8),
                          child: Text(
                            '还没有屏幕，点下面的「添加屏幕」开始。',
                            style: theme.textTheme.bodySmall,
                          ),
                        )
                      else
                        for (var i = 0; i < _drafts.length; i++)
                          _buildRow(context, i),
                    ],
                  ),
                ),
              ),
              if (_error != null)
                Padding(
                  padding: const EdgeInsets.only(top: 4, bottom: 4),
                  child: Text(
                    _error!,
                    style: theme.textTheme.bodySmall?.copyWith(
                      color: MeshColors.danger,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
              const SizedBox(height: 8),
              Row(
                children: [
                  Expanded(
                    child: SoftSecondaryButton(
                      key: const ValueKey('layout-add'),
                      label: '添加屏幕',
                      icon: Icons.add_rounded,
                      small: true,
                      height: 38,
                      onPressed: _addRect,
                    ),
                  ),
                  if (widget.api != null) ...[
                    const SizedBox(width: 8),
                    Expanded(
                      child: SoftSecondaryButton(
                        key: const ValueKey('layout-detect'),
                        label: _detecting ? '识别中…' : '识别本机屏幕',
                        icon: Icons.monitor_rounded,
                        small: true,
                        height: 38,
                        onPressed: _detecting ? null : _detectScreens,
                      ),
                    ),
                  ],
                ],
              ),
              const SizedBox(height: 14),
              Row(
                children: [
                  Expanded(
                    child: SoftSecondaryButton(
                      label: '取消',
                      height: 42,
                      onPressed: () => Navigator.of(context).pop(),
                    ),
                  ),
                  const SizedBox(width: 10),
                  Expanded(
                    child: SoftPrimaryButton(
                      key: const ValueKey('layout-save'),
                      label: '保存布局',
                      height: 42,
                      onPressed: _save,
                    ),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildCanvas(BuildContext context) {
    final theme = Theme.of(context);
    final worldW = math.max(1, _worldMaxX - _worldMinX);
    final worldH = math.max(1, _worldMaxY - _worldMinY);
    return SoftInset(
      padding: EdgeInsets.zero,
      radius: 16,
      child: SizedBox(
        height: _canvasHeight,
        width: double.infinity,
        child: LayoutBuilder(
          builder: (context, constraints) {
            final scale = math.min(
              constraints.maxWidth / worldW,
              constraints.maxHeight / worldH,
            );
            _scale = scale <= 0 ? 1 : scale;
            final offsetX = (constraints.maxWidth - worldW * scale) / 2;
            final offsetY = (constraints.maxHeight - worldH * scale) / 2;
            return ClipRRect(
              borderRadius: BorderRadius.circular(16),
              child: Stack(
                children: [
                  for (var i = 0; i < _drafts.length; i++)
                    Positioned(
                      left: offsetX + (_drafts[i].x - _worldMinX) * scale,
                      top: offsetY + (_drafts[i].y - _worldMinY) * scale,
                      width: math.max(12, _drafts[i].width * scale),
                      height: math.max(10, _drafts[i].height * scale),
                      child: GestureDetector(
                        key: ValueKey('layout-box-$i'),
                        behavior: HitTestBehavior.opaque,
                        onTap: () => setState(() => _selected = i),
                        onPanStart: (_) => setState(() => _startDrag(i)),
                        onPanUpdate: (details) => _updateDrag(details.delta),
                        onPanEnd: (_) => _dragIndex = -1,
                        onPanCancel: () => _dragIndex = -1,
                        child: AnimatedContainer(
                          duration: const Duration(milliseconds: 90),
                          margin: const EdgeInsets.all(1.5),
                          decoration: BoxDecoration(
                            color: _drafts[i].deviceId == widget.localId
                                ? MeshColors.primarySoft
                                : const Color(0xFFDCE1E8),
                            border: Border.all(
                              color: i == _selected
                                  ? MeshColors.primary
                                  : _drafts[i].deviceId == widget.localId
                                  ? const Color(0xFF8FA3D8)
                                  : const Color(0xFFB9C2D0),
                              width: i == _selected ? 2 : 1.2,
                            ),
                            borderRadius: BorderRadius.circular(8),
                          ),
                          alignment: Alignment.center,
                          child: Padding(
                            padding: const EdgeInsets.symmetric(horizontal: 3),
                            child: Column(
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                Text(
                                  _labelOf(_drafts[i].deviceId),
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: TextStyle(
                                    fontSize: 10.5,
                                    fontWeight: FontWeight.w700,
                                    color: _drafts[i].deviceId == widget.localId
                                        ? MeshColors.primaryText
                                        : MeshColors.text,
                                  ),
                                ),
                                if (_drafts[i].height * scale > 34)
                                  Text(
                                    '${_drafts[i].width}×${_drafts[i].height}',
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: theme.textTheme.labelSmall?.copyWith(
                                      fontSize: 9,
                                    ),
                                  ),
                              ],
                            ),
                          ),
                        ),
                      ),
                    ),
                  if (_drafts.isEmpty)
                    Center(
                      child: Text(
                        '点下方「添加屏幕」开始',
                        style: theme.textTheme.bodySmall,
                      ),
                    ),
                ],
              ),
            );
          },
        ),
      ),
    );
  }

  Widget _buildRow(BuildContext context, int index) {
    final draft = _drafts[index];
    final options = _deviceOptions();
    final selected = options.any((option) => option.key == draft.deviceId)
        ? draft.deviceId
        : options.first.key;
    final theme = Theme.of(context);
    return Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTap: () => setState(() => _selected = index),
        child: SoftInset(
          padding: const EdgeInsets.fromLTRB(12, 4, 4, 4),
          radius: 14,
          child: Row(
            children: [
              Expanded(
                child: DropdownButtonHideUnderline(
                  child: DropdownButton<String>(
                    key: ObjectKey(draft),
                    value: selected,
                    isExpanded: true,
                    isDense: true,
                    style: theme.textTheme.titleSmall,
                    iconEnabledColor: MeshColors.muted,
                    items: [
                      for (final option in options)
                        DropdownMenuItem(
                          value: option.key,
                          child: Text(
                            option.value,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                    ],
                    onChanged: (value) {
                      if (value != null) {
                        setState(() => draft.deviceId = value);
                      }
                    },
                  ),
                ),
              ),
              const SizedBox(width: 6),
              Text(
                '${draft.width}×${draft.height}',
                style: theme.textTheme.labelSmall,
              ),
              SoftIconButton(
                key: ValueKey('layout-delete-$index'),
                icon: Icons.delete_outline_rounded,
                tooltip: '删除这块屏',
                size: 32,
                onPressed: () => _remove(index),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
