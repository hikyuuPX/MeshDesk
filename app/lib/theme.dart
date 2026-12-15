import 'package:flutter/material.dart';

/// MeshDesk 设计令牌：灰蓝柔和拟态（Neumorphism Soft）。
///
/// 与 docs/design/tokens.css 保持同一组取值，改色请两边一起改。
abstract final class MeshColors {
  static const bg = Color(0xFFE9EDF2);
  static const surface = Color(0xFFE9EDF2);
  static const text = Color(0xFF2D3440);
  static const muted = Color(0xFF556072);
  static const line = Color(0xFFD3D9E1);
  static const primary = Color(0xFF3E5BD8);
  static const primaryInk = Color(0xFFFFFFFF);
  static const primaryText = Color(0xFF2B3FA8);
  static const primarySoft = Color(0xFFD1D9EE);
  static const green = Color(0xFF22A06B);
  static const danger = Color(0xFFB42318);
  static const screen = Color(0xFF1F2633);
  static const softTop = Color(0xFFDDE2EA);
  static const softBottom = Color(0xFFEEF1F5);
}

abstract final class MeshShadow {
  static const raised = <BoxShadow>[
    BoxShadow(color: Color(0xFFC8CED6), offset: Offset(6, 6), blurRadius: 14),
    BoxShadow(color: Color(0xFFFFFFFF), offset: Offset(-6, -6), blurRadius: 14),
  ];
  static const raisedSm = <BoxShadow>[
    BoxShadow(color: Color(0xFFC8CED6), offset: Offset(4, 4), blurRadius: 10),
    BoxShadow(color: Color(0xFFFFFFFF), offset: Offset(-4, -4), blurRadius: 10),
  ];
  static const raisedLg = <BoxShadow>[
    BoxShadow(color: Color(0xFFC8CED6), offset: Offset(10, 10), blurRadius: 22),
    BoxShadow(color: Color(0xFFFFFFFF), offset: Offset(-10, -10), blurRadius: 22),
  ];
  static const primary = <BoxShadow>[
    BoxShadow(color: Color(0x4D3E5BD8), offset: Offset(0, 4), blurRadius: 10),
  ];
}

/// 凹槽样式：用渐变模拟内阴影（Flutter 的 BoxDecoration 不支持 inset shadow）。
BoxDecoration softInsetBox({double radius = 14}) => BoxDecoration(
  borderRadius: BorderRadius.circular(radius),
  gradient: const LinearGradient(
    begin: Alignment.topLeft,
    end: Alignment.bottomRight,
    colors: [MeshColors.softTop, MeshColors.softBottom],
  ),
);

ThemeData buildMeshTheme() {
  final base = ThemeData(
    useMaterial3: true,
    brightness: Brightness.light,
    scaffoldBackgroundColor: MeshColors.bg,
    colorScheme: const ColorScheme.light(
      primary: MeshColors.primary,
      onPrimary: MeshColors.primaryInk,
      secondary: MeshColors.primary,
      onSecondary: MeshColors.primaryInk,
      surface: MeshColors.surface,
      onSurface: MeshColors.text,
      outline: MeshColors.muted,
      error: MeshColors.danger,
    ),
    splashFactory: NoSplash.splashFactory,
    highlightColor: Colors.transparent,
    hoverColor: Colors.transparent,
  );
  final text = const TextTheme(
    titleLarge: TextStyle(
      fontSize: 22,
      fontWeight: FontWeight.w800,
      height: 1.25,
      color: MeshColors.text,
      letterSpacing: 0.2,
    ),
    titleMedium: TextStyle(
      fontSize: 15,
      fontWeight: FontWeight.w700,
      height: 1.35,
      color: MeshColors.text,
    ),
    titleSmall: TextStyle(
      fontSize: 14,
      fontWeight: FontWeight.w700,
      height: 1.35,
      color: MeshColors.text,
    ),
    bodyMedium: TextStyle(
      fontSize: 13,
      height: 1.55,
      color: MeshColors.text,
    ),
    bodySmall: TextStyle(
      fontSize: 12,
      height: 1.55,
      color: MeshColors.muted,
    ),
    labelMedium: TextStyle(
      fontSize: 12,
      fontWeight: FontWeight.w600,
      color: MeshColors.muted,
    ),
    labelSmall: TextStyle(
      fontSize: 11,
      fontWeight: FontWeight.w600,
      color: MeshColors.muted,
    ),
  );
  return base.copyWith(
    textTheme: text,
    dialogTheme: DialogThemeData(
      backgroundColor: MeshColors.bg,
      surfaceTintColor: Colors.transparent,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(18)),
    ),
    snackBarTheme: SnackBarThemeData(
      backgroundColor: MeshColors.text,
      contentTextStyle: const TextStyle(color: Colors.white, fontSize: 13),
      behavior: SnackBarBehavior.floating,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
    ),
  );
}

/// 凸起卡片（--shadow-raised）。
class SoftCard extends StatelessWidget {
  const SoftCard({
    super.key,
    required this.child,
    this.padding = const EdgeInsets.all(18),
  });

  final Widget child;
  final EdgeInsetsGeometry padding;

  @override
  Widget build(BuildContext context) {
    return Container(
      decoration: BoxDecoration(
        color: MeshColors.surface,
        borderRadius: BorderRadius.circular(18),
        boxShadow: MeshShadow.raised,
      ),
      padding: padding,
      child: child,
    );
  }
}

/// 凹槽容器（输入框、分组、选中标签页）。
class SoftInset extends StatelessWidget {
  const SoftInset({
    super.key,
    this.child,
    this.padding = const EdgeInsets.all(12),
    this.radius = 14,
    this.width,
  });

  final Widget? child;
  final EdgeInsetsGeometry padding;
  final double radius;
  final double? width;

  @override
  Widget build(BuildContext context) {
    return Container(
      width: width,
      padding: padding,
      decoration: softInsetBox(radius: radius),
      child: child,
    );
  }
}

/// 页头：标题 + 状态点副标题，右侧放刷新等操作按钮。
class SoftPageHead extends StatelessWidget {
  const SoftPageHead({
    super.key,
    required this.title,
    this.subtitle,
    this.dotColor,
    this.actions = const [],
  });

  final String title;
  final String? subtitle;
  final Color? dotColor;
  final List<Widget> actions;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.only(bottom: 14),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(title, style: Theme.of(context).textTheme.titleLarge),
                if (subtitle != null) ...[
                  const SizedBox(height: 4),
                  Row(
                    children: [
                      if (dotColor != null) ...[
                        Container(
                          width: 7,
                          height: 7,
                          decoration: BoxDecoration(
                            color: dotColor,
                            shape: BoxShape.circle,
                          ),
                        ),
                        const SizedBox(width: 6),
                      ],
                      Expanded(
                        child: Text(
                          subtitle!,
                          style: Theme.of(context).textTheme.bodySmall,
                        ),
                      ),
                    ],
                  ),
                ],
              ],
            ),
          ),
          for (final action in actions) ...[const SizedBox(width: 8), action],
        ],
      ),
    );
  }
}

class SoftTag extends StatelessWidget {
  const SoftTag({
    super.key,
    required this.label,
    this.dotColor,
    this.primary = false,
    this.inset = true,
  });

  final String label;
  final Color? dotColor;
  final bool primary;
  final bool inset;

  @override
  Widget build(BuildContext context) {
    final textColor = primary ? MeshColors.primaryText : MeshColors.muted;
    return Container(
      height: 24,
      padding: const EdgeInsets.symmetric(horizontal: 9),
      decoration: primary
          ? BoxDecoration(
              color: MeshColors.primarySoft,
              borderRadius: BorderRadius.circular(999),
            )
          : inset
          ? softInsetBox(radius: 999)
          : BoxDecoration(
              color: MeshColors.surface,
              borderRadius: BorderRadius.circular(999),
            ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          if (dotColor != null) ...[
            Container(
              width: 6,
              height: 6,
              decoration: BoxDecoration(
                color: dotColor,
                shape: BoxShape.circle,
              ),
            ),
            const SizedBox(width: 5),
          ],
          Text(
            label,
            style: TextStyle(
              fontSize: 11,
              fontWeight: FontWeight.w600,
              color: textColor,
              height: 1.2,
            ),
          ),
        ],
      ),
    );
  }
}

class SoftIconButton extends StatelessWidget {
  const SoftIconButton({
    super.key,
    required this.icon,
    this.onPressed,
    this.tooltip,
    this.primary = false,
    this.size = 40,
  });

  final IconData icon;
  final VoidCallback? onPressed;
  final String? tooltip;
  final bool primary;
  final double size;

  @override
  Widget build(BuildContext context) {
    final button = GestureDetector(
      onTap: onPressed,
      behavior: HitTestBehavior.opaque,
      child: Container(
        width: size,
        height: size,
        decoration: BoxDecoration(
          color: primary ? MeshColors.primary : MeshColors.surface,
          shape: BoxShape.circle,
          boxShadow: primary ? MeshShadow.primary : MeshShadow.raisedSm,
        ),
        child: Icon(
          icon,
          size: size * 0.5,
          color: primary ? MeshColors.primaryInk : MeshColors.text,
        ),
      ),
    );
    final disabled = onPressed == null
        ? Opacity(opacity: 0.45, child: button)
        : button;
    return tooltip == null
        ? disabled
        : Tooltip(message: tooltip!, child: disabled);
  }
}

class SoftPrimaryButton extends StatelessWidget {
  const SoftPrimaryButton({
    super.key,
    required this.label,
    this.icon,
    this.onPressed,
    this.expand = false,
    this.height = 44,
    this.small = false,
  });

  final String label;
  final IconData? icon;
  final VoidCallback? onPressed;
  final bool expand;
  final double height;
  final bool small;

  @override
  Widget build(BuildContext context) {
    final content = Row(
      mainAxisSize: expand ? MainAxisSize.max : MainAxisSize.min,
      mainAxisAlignment: MainAxisAlignment.center,
      children: [
        if (icon != null) ...[
          Icon(icon, size: small ? 15 : 18, color: MeshColors.primaryInk),
          const SizedBox(width: 6),
        ],
        Text(
          label,
          style: TextStyle(
            fontSize: small ? 12 : 14,
            fontWeight: FontWeight.w700,
            color: MeshColors.primaryInk,
          ),
        ),
      ],
    );
    final button = GestureDetector(
      onTap: onPressed,
      behavior: HitTestBehavior.opaque,
      child: Container(
        height: height,
        width: expand ? double.infinity : null,
        padding: EdgeInsets.symmetric(horizontal: small ? 12 : 20),
        decoration: BoxDecoration(
          color: MeshColors.primary,
          borderRadius: BorderRadius.circular(14),
          boxShadow: MeshShadow.primary,
        ),
        alignment: Alignment.center,
        child: content,
      ),
    );
    return onPressed == null ? Opacity(opacity: 0.5, child: button) : button;
  }
}

class SoftSecondaryButton extends StatelessWidget {
  const SoftSecondaryButton({
    super.key,
    required this.label,
    this.icon,
    this.onPressed,
    this.expand = false,
    this.height = 44,
    this.small = false,
  });

  final String label;
  final IconData? icon;
  final VoidCallback? onPressed;
  final bool expand;
  final double height;
  final bool small;

  @override
  Widget build(BuildContext context) {
    final content = Row(
      mainAxisSize: expand ? MainAxisSize.max : MainAxisSize.min,
      mainAxisAlignment: MainAxisAlignment.center,
      children: [
        if (icon != null) ...[
          Icon(icon, size: small ? 15 : 17, color: MeshColors.text),
          const SizedBox(width: 6),
        ],
        Text(
          label,
          style: TextStyle(
            fontSize: small ? 12 : 13.5,
            fontWeight: FontWeight.w600,
            color: MeshColors.text,
          ),
        ),
      ],
    );
    final button = GestureDetector(
      onTap: onPressed,
      behavior: HitTestBehavior.opaque,
      child: Container(
        height: height,
        width: expand ? double.infinity : null,
        padding: EdgeInsets.symmetric(horizontal: small ? 12 : 18),
        decoration: BoxDecoration(
          color: MeshColors.surface,
          borderRadius: BorderRadius.circular(14),
          boxShadow: MeshShadow.raisedSm,
        ),
        alignment: Alignment.center,
        child: content,
      ),
    );
    return onPressed == null ? Opacity(opacity: 0.5, child: button) : button;
  }
}

/// 分段选择：整体凹槽、选中项凸起。
class SoftSegmented extends StatelessWidget {
  const SoftSegmented({
    super.key,
    required this.options,
    required this.selected,
    required this.onSelected,
  });

  final List<String> options;
  final int selected;
  final ValueChanged<int>? onSelected;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.all(4),
      decoration: softInsetBox(radius: 16),
      child: Row(
        children: [
          for (var i = 0; i < options.length; i++)
            Expanded(
              child: GestureDetector(
                onTap: onSelected == null ? null : () => onSelected!(i),
                behavior: HitTestBehavior.opaque,
                child: Container(
                  height: 34,
                  alignment: Alignment.center,
                  decoration: i == selected
                      ? BoxDecoration(
                          color: MeshColors.surface,
                          borderRadius: BorderRadius.circular(12),
                          boxShadow: MeshShadow.raisedSm,
                        )
                      : null,
                  child: Text(
                    options[i],
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      fontSize: 12.5,
                      fontWeight: FontWeight.w600,
                      color: i == selected
                          ? MeshColors.primaryText
                          : MeshColors.muted,
                    ),
                  ),
                ),
              ),
            ),
        ],
      ),
    );
  }
}

class SoftTabItem {
  const SoftTabItem(this.icon, this.label);

  final IconData icon;
  final String label;
}

/// 底部悬浮凹槽导航栏。
class SoftTabBar extends StatelessWidget {
  const SoftTabBar({
    super.key,
    required this.items,
    required this.index,
    required this.onChanged,
  });

  final List<SoftTabItem> items;
  final int index;
  final ValueChanged<int> onChanged;

  @override
  Widget build(BuildContext context) {
    return Container(
      margin: const EdgeInsets.fromLTRB(16, 4, 16, 14),
      height: 68,
      padding: const EdgeInsets.all(6),
      decoration: BoxDecoration(
        color: MeshColors.surface,
        borderRadius: BorderRadius.circular(24),
        boxShadow: MeshShadow.raised,
      ),
      child: Row(
        children: [
          for (var i = 0; i < items.length; i++)
            Expanded(
              child: GestureDetector(
                key: ValueKey('tab-$i'),
                onTap: () => onChanged(i),
                behavior: HitTestBehavior.opaque,
                child: AnimatedContainer(
                  duration: const Duration(milliseconds: 180),
                  decoration: i == index
                      ? softInsetBox(radius: 16)
                      : const BoxDecoration(),
                  child: Column(
                    mainAxisAlignment: MainAxisAlignment.center,
                    children: [
                      Icon(
                        items[i].icon,
                        size: 20,
                        color: i == index
                            ? MeshColors.primary
                            : MeshColors.muted,
                      ),
                      const SizedBox(height: 3),
                      Text(
                        items[i].label,
                        style: TextStyle(
                          fontSize: 11,
                          fontWeight: FontWeight.w600,
                          color: i == index
                              ? MeshColors.primaryText
                              : MeshColors.muted,
                          height: 1.1,
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
        ],
      ),
    );
  }
}

/// 数据小卡（凹槽）。
class SoftStatCard extends StatelessWidget {
  const SoftStatCard({super.key, required this.label, required this.value});

  final String label;
  final String value;

  @override
  Widget build(BuildContext context) {
    return SoftInset(
      padding: const EdgeInsets.all(12),
      radius: 14,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(label, style: Theme.of(context).textTheme.labelSmall),
          const SizedBox(height: 4),
          Text(
            value,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: const TextStyle(
              fontSize: 15,
              fontWeight: FontWeight.w800,
              color: MeshColors.text,
            ),
          ),
        ],
      ),
    );
  }
}

/// 输入框统一凹槽外观。
InputDecoration softInputDecoration({String? labelText, String? hintText}) =>
    InputDecoration(
      labelText: labelText,
      hintText: hintText,
      filled: true,
      fillColor: MeshColors.surface,
      contentPadding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
      labelStyle: const TextStyle(color: MeshColors.muted, fontSize: 12),
      hintStyle: const TextStyle(color: MeshColors.muted, fontSize: 12.5),
      border: OutlineInputBorder(
        borderRadius: BorderRadius.circular(14),
        borderSide: BorderSide.none,
      ),
      enabledBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(14),
        borderSide: BorderSide.none,
      ),
      focusedBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(14),
        borderSide: const BorderSide(color: MeshColors.primary, width: 1.4),
      ),
    );
