import 'dart:convert';

/// `meshd` 的健康状态。
class Health {
  const Health({required this.ok, this.version});

  final bool ok;
  final String? version;

  /// 解析 `/healthz` 响应；任何异常输入都按离线处理。
  static Health parse(int statusCode, String body) {
    if (statusCode != 200) {
      return const Health(ok: false);
    }
    try {
      final data = jsonDecode(body);
      if (data is Map<String, dynamic> && data['ok'] == true) {
        return Health(ok: true, version: data['version'] as String?);
      }
    } on FormatException {
      // 非法 JSON，落到下面的兜底。
    }
    return const Health(ok: false);
  }
}
