import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'api.dart';
import 'theme.dart';

/// 屏幕布局编辑器：用像素矩形描述每台设备（可多块屏）的相对位置。
class LayoutEditorDialog extends StatefulWidget {
  const LayoutEditorDialog({
    super.key,
    required this.layout,
    required this.localId,
    required this.localName,
    required this.desktopSize,
    required this.devices,
  });

  final List<LayoutRect> layout;
  final String localId;
  final String localName;
  final List<int> desktopSize;
  final List<PeerInfo> devices;

  @override
  State<LayoutEditorDialog> createState() => _LayoutEditorDialogState();
}

class _RectDraft {
  _RectDraft({
    required this.deviceId,
    required int x,
    required int y,
    required int width,
    required int height,
  }) : x = TextEditingController(text: '$x'),
       y = TextEditingController(text: '$y'),
       width = TextEditingController(text: '$width'),
       height = TextEditingController(text: '$height');

  String deviceId;
  final TextEditingController x;
  final TextEditingController y;
  final TextEditingController width;
  final TextEditingController height;

  void dispose() {
    x.dispose();
    y.dispose();
    width.dispose();
    height.dispose();
  }
}

class _LayoutEditorDialogState extends State<LayoutEditorDialog> {
  final List<_RectDraft> _drafts = [];
  String? _error;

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
  }

  @override
  void dispose() {
    for (final draft in _drafts) {
      draft.dispose();
    }
    super.dispose();
  }

  List<MapEntry<String, String>> _deviceOptions() {
    final labels = <String, String>{};
    labels[widget.localId] = widget.localName.isEmpty
        ? '本机'
        : '本机 · ${widget.localName}';
    for (final peer in widget.devices) {
      labels.putIfAbsent(
        peer.id,
        () => '${peer.name.isEmpty ? peer.id : peer.name}${peer.paired ? '' : '（未配对）'}',
      );
    }
    for (final draft in _drafts) {
      labels.putIfAbsent(draft.deviceId, () => draft.deviceId);
    }
    return labels.entries.toList();
  }

  void _addRect() {
    var rightEdge = 0;
    var top = 0;
    for (var i = 0; i < _drafts.length; i++) {
      final draft = _drafts[i];
      final x = int.tryParse(draft.x.text) ?? 0;
      final y = int.tryParse(draft.y.text) ?? 0;
      final width = int.tryParse(draft.width.text) ?? 0;
      if (x + width > rightEdge) {
        rightEdge = x + width;
      }
      if (i == 0) {
        top = y;
      }
    }
    final width = widget.desktopSize.isNotEmpty ? widget.desktopSize[0] : 1920;
    final height = widget.desktopSize.length > 1 ? widget.desktopSize[1] : 1080;
    setState(() {
      _error = null;
      _drafts.add(
        _RectDraft(
          deviceId: widget.localId,
          x: rightEdge,
          y: top,
          width: width,
          height: height,
        ),
      );
    });
  }

  void _remove(int index) {
    final removed = _drafts[index];
    setState(() {
      _drafts.removeAt(index);
      _error = null;
    });
    // 等旧的行从树上卸载后再释放控制器，避免 TextField 还在监听它。
    WidgetsBinding.instance.addPostFrameCallback((_) => removed.dispose());
  }

  void _save() {
    if (_drafts.isEmpty) {
      setState(() => _error = '至少需要一块屏幕');
      return;
    }
    final result = <LayoutRect>[];
    for (var i = 0; i < _drafts.length; i++) {
      final draft = _drafts[i];
      final x = int.tryParse(draft.x.text.trim());
      final y = int.tryParse(draft.y.text.trim());
      final width = int.tryParse(draft.width.text.trim());
      final height = int.tryParse(draft.height.text.trim());
      if (x == null || y == null || width == null || height == null) {
        setState(() => _error = '第 ${i + 1} 块屏的坐标和尺寸必须是整数');
        return;
      }
      if (width <= 0 || height <= 0) {
        setState(() => _error = '第 ${i + 1} 块屏的宽高必须大于 0');
        return;
      }
      final rect = LayoutRect(
        deviceId: draft.deviceId,
        x: x,
        y: y,
        width: width,
        height: height,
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
    final dialogWidth = (MediaQuery.sizeOf(context).width - 64).clamp(300.0, 520.0);
    return Dialog(
      backgroundColor: Colors.transparent,
      insetPadding: const EdgeInsets.all(16),
      child: Container(
        width: dialogWidth,
        padding: const EdgeInsets.all(18),
        decoration: BoxDecoration(
          color: MeshColors.bg,
          borderRadius: BorderRadius.circular(20),
          boxShadow: MeshShadow.raisedLg,
        ),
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
              '用像素坐标描述每台机器屏幕的位置：鼠标移到一块屏的边缘，就会进入相邻的那块屏。支持同一台机器多块屏。',
              style: theme.textTheme.bodySmall,
            ),
            const SizedBox(height: 12),
            ConstrainedBox(
              constraints: const BoxConstraints(maxHeight: 400),
              child: SingleChildScrollView(
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    if (_drafts.isEmpty)
                      Padding(
                        padding: const EdgeInsets.symmetric(vertical: 12),
                        child: Text(
                          '还没有屏幕，点下面的「添加屏幕」开始。',
                          style: theme.textTheme.bodySmall,
                        ),
                      )
                    else
                      for (var i = 0; i < _drafts.length; i++)
                        _buildRow(context, i),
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
                    SoftSecondaryButton(
                      key: const ValueKey('layout-add'),
                      label: '添加屏幕',
                      icon: Icons.add_rounded,
                      small: true,
                      height: 38,
                      onPressed: _addRect,
                    ),
                  ],
                ),
              ),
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
    );
  }

  Widget _buildRow(BuildContext context, int index) {
    final draft = _drafts[index];
    final options = _deviceOptions();
    final selected = options.any((option) => option.key == draft.deviceId)
        ? draft.deviceId
        : options.first.key;
    return Padding(
      padding: const EdgeInsets.only(bottom: 10),
      child: SoftInset(
        padding: const EdgeInsets.fromLTRB(12, 8, 4, 10),
        radius: 16,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Expanded(
                  child: DropdownButtonHideUnderline(
                    child: DropdownButton<String>(
                      key: ObjectKey(draft),
                      value: selected,
                      isExpanded: true,
                      isDense: true,
                      style: Theme.of(context).textTheme.titleSmall,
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
                SoftIconButton(
                  key: ValueKey('layout-delete-$index'),
                  icon: Icons.delete_outline_rounded,
                  tooltip: '删除这块屏',
                  size: 34,
                  onPressed: () => _remove(index),
                ),
              ],
            ),
            const SizedBox(height: 4),
            Row(
              children: [
                _NumField(
                  fieldKey: ValueKey('layout-x-$index'),
                  label: 'X',
                  controller: draft.x,
                ),
                _NumField(
                  fieldKey: ValueKey('layout-y-$index'),
                  label: 'Y',
                  controller: draft.y,
                ),
                _NumField(
                  fieldKey: ValueKey('layout-w-$index'),
                  label: '宽',
                  controller: draft.width,
                ),
                _NumField(
                  fieldKey: ValueKey('layout-h-$index'),
                  label: '高',
                  controller: draft.height,
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _NumField extends StatelessWidget {
  const _NumField({
    required this.fieldKey,
    required this.label,
    required this.controller,
  });

  final Key fieldKey;
  final String label;
  final TextEditingController controller;

  @override
  Widget build(BuildContext context) {
    return Expanded(
      child: Padding(
        padding: const EdgeInsets.only(right: 8),
        child: TextField(
          key: fieldKey,
          controller: controller,
          keyboardType: const TextInputType.numberWithOptions(signed: true),
          inputFormatters: [
            FilteringTextInputFormatter.allow(RegExp(r'^-?\d*')),
          ],
          style: Theme.of(context).textTheme.titleSmall,
          decoration: softInputDecoration(labelText: label),
        ),
      ),
    );
  }
}
