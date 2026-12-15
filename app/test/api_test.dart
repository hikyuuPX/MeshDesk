import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:meshdesk/api.dart';

void main() {
  late HttpServer server;
  late MeshDeskApi api;
  String? lastAuth;
  String? lastMethod;
  String? lastPath;
  Object? lastBody;
  int statusCode = 200;
  Object? responseBody;

  setUp(() async {
    statusCode = 200;
    responseBody = null;
    lastAuth = null;
    lastMethod = null;
    lastPath = null;
    lastBody = null;
    server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    server.listen((request) async {
      lastAuth = request.headers.value(HttpHeaders.authorizationHeader);
      lastMethod = request.method;
      lastPath = request.uri.path;
      final raw = await utf8.decoder.bind(request).join();
      lastBody = raw.isEmpty ? null : jsonDecode(raw);
      request.response.statusCode = statusCode;
      if (statusCode == 204 || responseBody == null) {
        await request.response.close();
        return;
      }
      request.response.headers.contentType = ContentType.json;
      request.response.write(jsonEncode(responseBody));
      await request.response.close();
    });
    api = MeshDeskApi(
      baseUrl: 'http://127.0.0.1:${server.port}',
      token: 'test-token',
    );
  });

  tearDown(() async {
    api.close();
    await server.close(force: true);
  });

  test('status 解析与鉴权头', () async {
    responseBody = {
      'device': {
        'id': 'a1',
        'name': 'pc-a',
        'platform': 'linux',
        'role': 'hub',
      },
      'listen': '127.0.0.1:47800',
      'peers_discovered': 2,
      'paired_peers': 1,
      'active_session': 'b2',
      'input_backend': 'uinput',
      'desktop_size': [4480, 1440],
      'capture': {
        'running': true,
        'devices': [
          {'path': '/dev/input/event1', 'name': 'mouse', 'kind': 'pointer'},
        ],
        'position': [4480.0, 360.0],
        'active_peer': 'b2',
        'error': null,
      },
    };
    final status = await api.status();
    expect(lastAuth, 'Bearer test-token');
    expect(lastPath, '/api/v1/status');
    expect(status.device.name, 'pc-a');
    expect(status.activeSession, 'b2');
    expect(status.inputBackend, 'uinput');
    expect(status.desktopSize, [4480, 1440]);
    expect(status.capture.running, isTrue);
    expect(status.capture.devices.single.kind, 'pointer');
    expect(status.capture.position, [4480.0, 360.0]);
    expect(status.capture.activePeer, 'b2');
  });

  test('设备列表与连接请求', () async {
    responseBody = [
      {
        'id': 'b2',
        'name': 'pc-b',
        'platform': 'linux',
        'role': 'node',
        'address': '192.168.2.39:47802',
        'paired': true,
        'online': true,
      },
    ];
    final devices = await api.devices();
    expect(devices.single.name, 'pc-b');
    expect(devices.single.paired, isTrue);
    expect(devices.single.address, '192.168.2.39:47802');

    statusCode = 200;
    responseBody = {'active': true, 'peer_id': 'b2'};
    await api.connectPeer('b2');
    expect(lastMethod, 'POST');
    expect(lastPath, '/api/v1/sessions');
    expect(lastBody, {'peer_id': 'b2'});
  });

  test('剪贴板读写', () async {
    responseBody = {'text': 'hello'};
    expect(await api.clipboardGet(), 'hello');
    expect(lastMethod, 'GET');
    expect(lastPath, '/api/v1/clipboard');

    statusCode = 204;
    responseBody = null;
    await api.clipboardSet('world');
    expect(lastMethod, 'PUT');
    expect(lastBody, {'text': 'world'});
  });

  test('错误响应解析 message', () async {
    statusCode = 409;
    responseBody = {
      'error': {'code': 'conflict', 'message': '没有活动会话'},
    };
    await expectLater(
      api.disconnect(),
      throwsA(
        isA<ApiException>()
            .having((e) => e.message, 'message', '没有活动会话')
            .having((e) => e.statusCode, 'statusCode', 409),
      ),
    );
  });

  test('布局解析', () async {
    responseBody = {
      'id': 'a1',
      'layout': [
        {'device_id': 'a1', 'x': 0, 'y': 0, 'width': 4480, 'height': 1440},
        {'device_id': 'b2', 'x': 4480, 'y': 360, 'width': 1920, 'height': 1080},
      ],
    };
    final layout = await api.layout();
    expect(layout, hasLength(2));
    expect(layout[1].deviceId, 'b2');
    expect(layout[1].x, 4480);
    expect(layout[1].height, 1080);
  });

  test('token 路径在 Linux 遵循 XDG 约定', () {
    if (!Platform.isLinux) {
      return;
    }
    final path = MeshDeskApi.defaultTokenPath();
    expect(path.endsWith('token'), isTrue);
    expect(path.contains('meshdesk'), isTrue);
  });

  test('保存布局与停止服务请求', () async {
    responseBody = {
      'layout': [
        {'device_id': 'a1', 'x': 0, 'y': 0, 'width': 4480, 'height': 1440},
      ],
      'desktop_size': [4480, 1440],
    };
    final layout = await api.setLayout(const [
      LayoutRect(deviceId: 'a1', x: 0, y: 0, width: 4480, height: 1440),
    ]);
    expect(layout.single.deviceId, 'a1');
    expect(lastMethod, 'PUT');
    expect(lastPath, '/api/v1/layout');
    expect(lastBody, {
      'layout': [
        {'device_id': 'a1', 'x': 0, 'y': 0, 'width': 4480, 'height': 1440},
      ],
    });

    responseBody = {'ok': true};
    await api.shutdown();
    expect(lastMethod, 'POST');
    expect(lastPath, '/api/v1/shutdown');
  });
}
