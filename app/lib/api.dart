import 'dart:convert';
import 'dart:io';

/// 本机守护进程的默认 API 地址。
const defaultDaemonBaseUrl = 'http://127.0.0.1:47800';

/// 守护进程 API 返回的错误（非 2xx 或连接失败）。
class ApiException implements Exception {
  ApiException(this.message, {this.statusCode});

  final String message;
  final int? statusCode;

  @override
  String toString() => message;
}

/// 守护进程创建的设备身份。
class DeviceIdentity {
  const DeviceIdentity({
    required this.id,
    required this.name,
    required this.platform,
    required this.role,
  });

  final String id;
  final String name;
  final String platform;
  final String role;

  static DeviceIdentity fromJson(Map<String, dynamic> json) {
    return DeviceIdentity(
      id: json['id'] as String? ?? '',
      name: json['name'] as String? ?? '',
      platform: json['platform'] as String? ?? '',
      role: json['role'] as String? ?? '',
    );
  }
}

/// 发现到或已配对的对端。
class PeerInfo {
  const PeerInfo({
    required this.id,
    required this.name,
    required this.platform,
    required this.role,
    required this.paired,
    required this.online,
    this.address,
  });

  final String id;
  final String name;
  final String platform;
  final String role;
  final String? address;
  final bool paired;
  final bool online;

  static PeerInfo fromJson(Map<String, dynamic> json) {
    return PeerInfo(
      id: json['id'] as String? ?? '',
      name: json['name'] as String? ?? '',
      platform: json['platform'] as String? ?? '',
      role: json['role'] as String? ?? '',
      address: json['address'] as String?,
      paired: json['paired'] as bool? ?? false,
      online: json['online'] as bool? ?? false,
    );
  }
}

/// 被抓取的物理输入设备。
class CaptureDevice {
  const CaptureDevice({required this.name, required this.kind, this.path});

  final String name;
  final String kind;
  final String? path;

  static CaptureDevice fromJson(Map<String, dynamic> json) {
    return CaptureDevice(
      name: json['name'] as String? ?? '未知设备',
      kind: json['kind'] as String? ?? '',
      path: json['path'] as String?,
    );
  }
}

/// 输入抓取与跨屏路由状态。
class CaptureStatus {
  const CaptureStatus({
    required this.running,
    required this.devices,
    required this.position,
    required this.activePeer,
    this.error,
  });

  final bool running;
  final List<CaptureDevice> devices;
  final List<double> position;
  final String? activePeer;
  final String? error;

  static const empty = CaptureStatus(
    running: false,
    devices: [],
    position: [0, 0],
    activePeer: null,
  );

  static CaptureStatus fromJson(Map<String, dynamic> json) {
    final devices = (json['devices'] as List? ?? const [])
        .whereType<Map<String, dynamic>>()
        .map(CaptureDevice.fromJson)
        .toList();
    final position = (json['position'] as List? ?? const [0, 0])
        .map((value) => (value as num?)?.toDouble() ?? 0)
        .toList();
    return CaptureStatus(
      running: json['running'] as bool? ?? false,
      devices: devices,
      position: position.length >= 2 ? position : [0, 0],
      activePeer: json['active_peer'] as String?,
      error: json['error'] as String?,
    );
  }
}

/// `GET /api/v1/status`。
class DaemonStatus {
  const DaemonStatus({
    required this.device,
    required this.peersDiscovered,
    required this.pairedPeers,
    required this.inputBackend,
    required this.capture,
    required this.listen,
    this.activeSession,
    this.desktopSize = const [1920, 1080],
    this.version = '',
  });

  final DeviceIdentity device;
  final int peersDiscovered;
  final int pairedPeers;
  final String listen;
  final String? activeSession;
  final String inputBackend;
  final CaptureStatus capture;

  /// 守护进程版本号；老版本接口没有该字段时为空字符串。
  final String version;

  /// 本机桌面像素尺寸（本机所有屏幕的包围盒），布局编辑时用作默认尺寸。
  final List<int> desktopSize;

  static DaemonStatus fromJson(Map<String, dynamic> json) {
    final device = DeviceIdentity.fromJson(
      json['device'] as Map<String, dynamic>? ?? const {},
    );
    final rawSize = json['desktop_size'] as List? ?? const [1920, 1080];
    final desktopSize = rawSize.map((value) => (value as num?)?.toInt() ?? 0).toList();
    return DaemonStatus(
      device: device,
      version: json['version'] as String? ?? '',
      peersDiscovered: json['peers_discovered'] as int? ?? 0,
      pairedPeers: json['paired_peers'] as int? ?? 0,
      listen: json['listen'] as String? ?? '',
      activeSession: json['active_session'] as String?,
      inputBackend: json['input_backend'] as String? ?? '未知',
      desktopSize: desktopSize.length == 2 ? desktopSize : const [1920, 1080],
      capture: CaptureStatus.fromJson(
        json['capture'] as Map<String, dynamic>? ?? const {},
      ),
    );
  }
}

/// 布局里的一块屏。
class LayoutRect {
  const LayoutRect({
    required this.deviceId,
    required this.x,
    required this.y,
    required this.width,
    required this.height,
  });

  final String deviceId;
  final int x;
  final int y;
  final int width;
  final int height;

  Map<String, dynamic> toJson() {
    return {
      'device_id': deviceId,
      'x': x,
      'y': y,
      'width': width,
      'height': height,
    };
  }

  static LayoutRect fromJson(Map<String, dynamic> json) {
    return LayoutRect(
      deviceId: json['device_id'] as String? ?? '',
      x: json['x'] as int? ?? 0,
      y: json['y'] as int? ?? 0,
      width: json['width'] as int? ?? 0,
      height: json['height'] as int? ?? 0,
    );
  }
}

/// 本机系统识别到的一块屏幕（`xrandr --listmonitors`）。
class DetectedScreen {
  const DetectedScreen({
    required this.name,
    required this.x,
    required this.y,
    required this.width,
    required this.height,
  });

  final String name;
  final int x;
  final int y;
  final int width;
  final int height;

  static DetectedScreen fromJson(Map<String, dynamic> json) {
    return DetectedScreen(
      name: json['name'] as String? ?? '屏幕',
      x: json['x'] as int? ?? 0,
      y: json['y'] as int? ?? 0,
      width: json['width'] as int? ?? 1920,
      height: json['height'] as int? ?? 1080,
    );
  }
}

/// 守护进程配置的可编辑子集（`GET/PUT /api/v1/config`）。
class AppConfig {
  const AppConfig({
    required this.deviceName,
    required this.listen,
    required this.linkListen,
    required this.discoveryEnabled,
    required this.discoveryPort,
  });

  final String deviceName;
  final String listen;
  final String linkListen;
  final bool discoveryEnabled;
  final int discoveryPort;

  static AppConfig fromJson(Map<String, dynamic> json) {
    final discovery =
        json['discovery'] as Map<String, dynamic>? ?? const <String, dynamic>{};
    return AppConfig(
      deviceName: json['device_name'] as String? ?? '',
      listen: json['listen'] as String? ?? '',
      linkListen: json['link_listen'] as String? ?? '',
      discoveryEnabled: discovery['enabled'] as bool? ?? true,
      discoveryPort: (discovery['port'] as num?)?.toInt() ?? 47801,
    );
  }
}

/// `PUT /api/v1/config` 的结果。
class ConfigUpdateResult {
  const ConfigUpdateResult({required this.config, required this.restartRequired});

  final AppConfig config;
  final bool restartRequired;

  static ConfigUpdateResult fromJson(Map<String, dynamic> json) {
    return ConfigUpdateResult(
      config: AppConfig.fromJson(
        json['config'] as Map<String, dynamic>? ?? const <String, dynamic>{},
      ),
      restartRequired: json['restart_required'] as bool? ?? false,
    );
  }
}

/// 当前配对码状态。
class PairingInfo {
  const PairingInfo({required this.active, this.code, this.remainingSeconds = 0});

  final bool active;
  final String? code;
  final int remainingSeconds;

  static PairingInfo fromJson(Map<String, dynamic> json) {
    return PairingInfo(
      active: json['active'] as bool? ?? false,
      code: json['code'] as String?,
      remainingSeconds: json['remaining_s'] as int? ?? 0,
    );
  }
}

/// `meshd` 本地 API 的轻量客户端（纯 `dart:io`，不引入额外依赖）。
class MeshDeskApi {
  MeshDeskApi({
    String baseUrl = defaultDaemonBaseUrl,
    required this.token,
    HttpClient? client,
  }) : _base = Uri.parse(baseUrl),
       _client = client ?? (HttpClient()..connectionTimeout = const Duration(seconds: 2));

  final Uri _base;
  final String token;
  final HttpClient _client;

  /// Token 文件位置与 Rust 端 `directories::ProjectDirs` 保持一致。
  static String defaultTokenPath() {
    final override = Platform.environment['MESHDESK_STATE_DIR'];
    if (override != null && override.isNotEmpty) {
      return '$override${Platform.pathSeparator}token';
    }
    final sep = Platform.pathSeparator;
    if (Platform.isWindows) {
      final appData = Platform.environment['APPDATA'] ?? '';
      return '$appData${sep}meshdesk${sep}meshdesk${sep}config${sep}token';
    }
    if (Platform.isMacOS) {
      final home = Platform.environment['HOME'] ?? '';
      return '$home${sep}Library${sep}Application Support${sep}dev.meshdesk.meshdesk${sep}token';
    }
    final xdg = Platform.environment['XDG_CONFIG_HOME'];
    if (xdg != null && xdg.isNotEmpty) {
      return '$xdg${sep}meshdesk${sep}token';
    }
    final home = Platform.environment['HOME'] ?? '';
    return '$home$sep.config${sep}meshdesk${sep}token';
  }

  /// 同步读取 token，用于界面启动时立刻判断本机服务是否已经初始化。
  static String readTokenSync([String? path]) {
    final file = File(path ?? defaultTokenPath());
    try {
      final token = file.readAsStringSync().trim();
      if (token.isEmpty) {
        throw ApiException('token 文件为空：${file.path}');
      }
      return token;
    } on FileSystemException {
      throw ApiException('找不到 token 文件：${file.path}\n请先启动本机服务');
    }
  }

  /// 读取 token；文件不存在或为空时抛出 [ApiException]。
  static Future<String> readToken([String? path]) async {
    final file = File(path ?? defaultTokenPath());
    try {
      final token = (await file.readAsString()).trim();
      if (token.isEmpty) {
        throw ApiException('token 文件为空：${file.path}');
      }
      return token;
    } on FileSystemException {
      throw ApiException('找不到 token 文件：${file.path}\n请先启动本机服务');
    }
  }

  Future<dynamic> _request(
    String method,
    String path, {
    Object? body,
    bool auth = true,
  }) async {
    final HttpClientResponse response;
    final String text;
    try {
      final request = await _client.openUrl(method, _base.resolve(path));
      request.headers.set(HttpHeaders.acceptHeader, 'application/json');
      if (auth) {
        request.headers.set(HttpHeaders.authorizationHeader, 'Bearer $token');
      }
      if (body != null) {
        request.headers.contentType = ContentType.json;
        request.write(jsonEncode(body));
      }
      response = await request.close();
      text = await response.transform(utf8.decoder).join();
    } on IOException catch (err) {
      throw ApiException('无法连接 meshd：$err');
    }

    if (response.statusCode >= 200 && response.statusCode < 300) {
      if (text.isEmpty) {
        return null;
      }
      return jsonDecode(text);
    }

    var message = 'HTTP ${response.statusCode}';
    try {
      final data = jsonDecode(text);
      if (data is Map<String, dynamic> && data['error'] is Map<String, dynamic>) {
        final error = data['error'] as Map<String, dynamic>;
        message = error['message']?.toString() ?? message;
      }
    } on FormatException {
      // 响应不是 JSON，保留 HTTP 状态码。
    }
    throw ApiException(message, statusCode: response.statusCode);
  }

  Future<DaemonStatus> status() async {
    final data = await _request('GET', '/api/v1/status');
    return DaemonStatus.fromJson(data as Map<String, dynamic>);
  }

  Future<List<PeerInfo>> devices() async {
    final data = await _request('GET', '/api/v1/devices');
    return (data as List? ?? const [])
        .whereType<Map<String, dynamic>>()
        .map(PeerInfo.fromJson)
        .toList();
  }

  Future<void> connectPeer(String peerId) async {
    await _request('POST', '/api/v1/sessions', body: {'peer_id': peerId});
  }

  Future<void> disconnect() async {
    await _request('DELETE', '/api/v1/sessions');
  }

  Future<CaptureStatus> setCapture(bool enabled) async {
    final data = await _request(
      'POST',
      '/api/v1/capture',
      body: {'enabled': enabled},
    );
    return CaptureStatus.fromJson(data as Map<String, dynamic>);
  }

  Future<CaptureStatus> switchTo(String target) async {
    final data = await _request(
      'POST',
      '/api/v1/switch',
      body: {'target': target},
    );
    return CaptureStatus.fromJson(data as Map<String, dynamic>);
  }

  Future<PairingInfo> pairingStatus() async {
    final data = await _request('GET', '/api/v1/pairing');
    return PairingInfo.fromJson(data as Map<String, dynamic>);
  }

  Future<PairingInfo> issuePairing() async {
    final data = await _request('POST', '/api/v1/pairing');
    return PairingInfo.fromJson(data as Map<String, dynamic>);
  }

  Future<void> pair(String peerId, String code) async {
    await _request('POST', '/api/v1/pair', body: {'peer_id': peerId, 'code': code});
  }

  Future<String?> clipboardGet() async {
    final data = await _request('GET', '/api/v1/clipboard');
    return (data as Map<String, dynamic>)['text'] as String?;
  }

  Future<void> clipboardSet(String text) async {
    await _request('PUT', '/api/v1/clipboard', body: {'text': text});
  }

  /// 读取守护进程可编辑配置。
  Future<AppConfig> config() async {
    final data = await _request('GET', '/api/v1/config');
    return AppConfig.fromJson(data as Map<String, dynamic>? ?? const {});
  }

  /// 保存配置；返回后端持久化后的配置与是否需要重启服务才能生效。
  Future<ConfigUpdateResult> updateConfig({
    String? deviceName,
    String? listen,
    String? linkListen,
    bool? discoveryEnabled,
    int? discoveryPort,
  }) async {
    final data = await _request(
      'PUT',
      '/api/v1/config',
      body: {
        'device_name': ?deviceName,
        'listen': ?listen,
        'link_listen': ?linkListen,
        'discovery_enabled': ?discoveryEnabled,
        'discovery_port': ?discoveryPort,
      },
    );
    return ConfigUpdateResult.fromJson(
      data as Map<String, dynamic>? ?? const {},
    );
  }

  /// 让守护进程识别本机真实屏幕（Linux X11 走 xrandr，其余返回空列表）。
  Future<List<DetectedScreen>> detectScreens() async {
    final data = await _request('GET', '/api/v1/screens');
    final screens = (data as Map<String, dynamic>?)?['screens'] as List? ?? const [];
    return screens
        .whereType<Map<String, dynamic>>()
        .map(DetectedScreen.fromJson)
        .toList();
  }

  Future<List<LayoutRect>> layout() async {
    final data = await _request('GET', '/api/v1/config');
    final layout = (data as Map<String, dynamic>)['layout'] as List? ?? const [];
    return layout
        .whereType<Map<String, dynamic>>()
        .map(LayoutRect.fromJson)
        .toList();
  }

  /// 保存共享屏幕布局（写回本机 config.toml）。
  Future<List<LayoutRect>> setLayout(List<LayoutRect> layout) async {
    final data = await _request(
      'PUT',
      '/api/v1/layout',
      body: {'layout': layout.map((rect) => rect.toJson()).toList()},
    );
    final saved = (data as Map<String, dynamic>?)?['layout'] as List?;
    if (saved == null) {
      return layout;
    }
    return saved
        .whereType<Map<String, dynamic>>()
        .map(LayoutRect.fromJson)
        .toList();
  }

  /// 请求对端开始/停止串流；`width`/`height` 省略表示“原始”，跟随对端桌面尺寸。
  Future<void> stream(
    bool enabled, {
    int? width,
    int? height,
    int fps = 30,
    int bitrateKbps = 8000,
  }) async {
    await _request(
      'POST',
      '/api/v1/stream',
      body: {
        'enabled': enabled,
        if (enabled) 'width': width ?? 0,
        if (enabled) 'height': height ?? 0,
        if (enabled) 'fps': fps,
        if (enabled) 'bitrate_kbps': bitrateKbps,
      },
    );
  }

  /// 连接画面预览通道；守护进程以二进制 WebSocket 消息推送 JPEG 帧。
  Future<WebSocket> videoSocket() {
    final scheme = _base.scheme == 'https' ? 'wss' : 'ws';
    final url = _base.replace(scheme: scheme, path: '/api/v1/video').toString();
    return WebSocket.connect(
      url,
      headers: {HttpHeaders.authorizationHeader: 'Bearer $token'},
    );
  }

  /// 把一条输入事件转发给当前活动会话（画面窗口把本机键鼠送回对端时使用）。
  Future<void> forwardInput(Map<String, dynamic> event) async {
    await _request('POST', '/api/v1/forward', body: event);
  }

  /// 请求守护进程退出；退出后本机服务可由界面再次启动。
  Future<void> shutdown() async {
    await _request('POST', '/api/v1/shutdown');
  }

  void close() => _client.close(force: true);
}
