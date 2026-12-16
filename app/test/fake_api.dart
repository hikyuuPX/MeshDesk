import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:meshdesk/api.dart';

/// 返回一个使用假 HTTP 后端的 [MeshDeskApi]，用于界面测试。
MeshDeskApi fakeApi([FakeClient? client]) =>
    MeshDeskApi(token: 'test-token', client: client ?? FakeClient());

class FakeClient implements HttpClient {
  String? lastMethod;
  String? lastPath;
  Object? lastBody;
  final List<String> requests = <String>[];
  final List<Object?> bodies = <Object?>[];

  @override
  Future<HttpClientRequest> openUrl(String method, Uri url) async {
    lastMethod = method;
    lastPath = url.path;
    lastBody = null;
    requests.add('$method ${url.path}');
    return _FakeRequest(this, method, url);
  }

  @override
  void close({bool force = false}) {}

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

class _FakeRequest implements HttpClientRequest {
  _FakeRequest(this.client, this.requestMethod, this.url);

  final FakeClient client;
  final String requestMethod;
  final Uri url;
  final _FakeHeaders _headers = _FakeHeaders();

  @override
  HttpHeaders get headers => _headers;

  @override
  void write(Object? object) {
    if (object is String && object.isNotEmpty) {
      try {
        client.lastBody = jsonDecode(object);
      } on FormatException {
        client.lastBody = object;
      }
      client.bodies.add(client.lastBody);
    }
  }

  @override
  Future<HttpClientResponse> close() async {
    return _FakeResponse(_body(requestMethod, url.path));
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);

  static String _body(String method, String path) {
    if (path == '/api/v1/status') {
      return jsonEncode({
        'device': {
          'id': 'dev-a',
          'name': 'PC-A',
          'platform': 'linux',
          'role': 'hub',
        },
        'peers_discovered': 2,
        'paired_peers': 1,
        'listen': '0.0.0.0:47800',
        'active_session': 'dev-b',
        'input_backend': 'uinput',
        'desktop_size': [4480, 1440],
        'capture': {
          'running': false,
          'active_peer': null,
          'position': [960.0, 540.0],
          'devices': [
            {
              'path': '/dev/input/event3',
              'name': 'Razer Mouse',
              'kind': 'mouse',
            },
          ],
          'error': null,
        },
      });
    }
    if (path == '/api/v1/devices') {
      return jsonEncode([
        {
          'id': 'dev-b',
          'name': 'PC-B',
          'platform': 'linux',
          'role': 'node',
          'address': '192.168.2.39',
          'paired': true,
          'online': true,
        },
        {
          'id': 'dev-c',
          'name': 'PC-C',
          'platform': 'windows',
          'role': 'node',
          'address': '192.168.2.52',
          'paired': false,
          'online': false,
        },
      ]);
    }
    if (path == '/api/v1/config') {
      return jsonEncode({
        'device_name': 'PC-A',
        'listen': '127.0.0.1:47800',
        'link_listen': '0.0.0.0:47802',
        'discovery': {'enabled': true, 'port': 47801},
        'layout': [
          {
            'device_id': 'dev-a',
            'x': 0,
            'y': 0,
            'width': 2560,
            'height': 1440,
          },
          {
            'device_id': 'dev-b',
            'x': 2560,
            'y': 0,
            'width': 1920,
            'height': 1080,
          },
        ],
      });
    }
    if (path == '/api/v1/screens') {
      return jsonEncode({
        'screens': [
          {'name': 'HDMI-1', 'x': 0, 'y': 0, 'width': 2560, 'height': 1440},
          {'name': 'eDP-1', 'x': 2560, 'y': 360, 'width': 1920, 'height': 1080},
        ],
      });
    }
    if (path == '/api/v1/pairing') {
      return jsonEncode({
        'active': true,
        'code': '123456',
        'remaining_s': 240,
      });
    }
    if (path == '/api/v1/clipboard') {
      return jsonEncode({'text': 'hello from test'});
    }
    return jsonEncode({'ok': true});
  }
}

class _FakeHeaders implements HttpHeaders {
  @override
  void set(String name, Object value, {bool preserveHeaderCase = false}) {}

  @override
  void add(String name, Object value, {bool preserveHeaderCase = false}) {}

  @override
  ContentType? get contentType => ContentType.json;

  @override
  set contentType(ContentType? value) {}

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

class _FakeResponse extends Stream<List<int>> implements HttpClientResponse {
  _FakeResponse(this.text);

  final String text;

  @override
  int get statusCode => 200;

  @override
  HttpHeaders get headers => _FakeHeaders();

  @override
  StreamSubscription<List<int>> listen(
    void Function(List<int> event)? onData, {
    Function? onError,
    void Function()? onDone,
    bool? cancelOnError,
  }) {
    return Stream<List<int>>.value(utf8.encode(text)).listen(
      onData,
      onError: onError,
      onDone: onDone,
      cancelOnError: cancelOnError,
    );
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}
