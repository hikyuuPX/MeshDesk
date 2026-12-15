import 'dart:async';

import 'package:dbus/dbus.dart';

const _serviceName = 'org.meshdesk.Tray';
final _itemPath = DBusObjectPath('/StatusNotifierItem');
final _menuPath = DBusObjectPath('/Menu');
const _itemInterface = 'org.kde.StatusNotifierItem';
const _menuInterface = 'com.canonical.dbusmenu';

/// 通过 StatusNotifierItem + com.canonical.dbusmenu 在系统托盘中显示图标。
///
/// 采用纯 Dart（dbus 包）实现，避免依赖 libayatana-appindicator 原生库；
/// GNOME 需要安装 AppIndicator 扩展，KDE 等桌面原生支持。
class MeshTray {
  MeshTray({
    required this.onShow,
    required this.onQuit,
    this.onToggleCapture,
  });

  final Future<void> Function() onShow;
  final Future<void> Function() onQuit;
  final Future<void> Function()? onToggleCapture;

  DBusClient? _client;
  StreamSubscription<DBusNameOwnerChangedEvent>? _watchSubscription;
  bool _started = false;

  Future<void> start() async {
    if (_started) {
      return;
    }
    _started = true;
    try {
      final client = DBusClient.session();
      _client = client;
      await client.registerObject(
        _TrayItem(onActivate: onShow, onSecondaryActivate: onShow),
      );
      await client.registerObject(_TrayMenu(onShow: onShow, onQuit: onQuit));
      await client.requestName(
        _serviceName,
        flags: {DBusRequestNameFlag.replaceExisting},
      );
      await _registerWithWatcher();
      _watchSubscription = client.nameOwnerChanged.listen((event) {
        if (event.name == 'org.kde.StatusNotifierWatcher' &&
            event.newOwner != null) {
          unawaited(_registerWithWatcher());
        }
      });
    } on Object {
      // 没有托盘宿主时忽略；主窗口功能不受影响。
    }
  }

  Future<void> _registerWithWatcher() async {
    final client = _client;
    if (client == null) {
      return;
    }
    try {
      await client.callMethod(
        destination: 'org.kde.StatusNotifierWatcher',
        path: DBusObjectPath('/StatusNotifierWatcher'),
        interface: 'org.kde.StatusNotifierWatcher',
        name: 'RegisterStatusNotifierItem',
        values: [DBusString(_serviceName)],
      );
    } on Object {
      // 托盘宿主可能稍后才启动（扩展加载），由 nameOwnerChanged 重试。
    }
  }

  Future<void> dispose() async {
    await _watchSubscription?.cancel();
    _watchSubscription = null;
    await _client?.close();
    _client = null;
  }
}

class _TrayItem extends DBusObject {
  _TrayItem({required this.onActivate, required this.onSecondaryActivate})
    : super(_itemPath);

  final Future<void> Function() onActivate;
  final Future<void> Function() onSecondaryActivate;

  static const _iconName = 'input-mouse-symbolic';

  Map<String, DBusValue> _properties() => {
    'Category': DBusString('ApplicationStatus'),
    'Id': DBusString('meshdesk'),
    'Title': DBusString('MeshDesk'),
    'Status': DBusString('Active'),
    'IconName': DBusString(_iconName),
    'IconThemePath': DBusString(''),
    'IconPixmap': DBusArray(DBusSignature('(iiay)'), []),
    'OverlayIconName': DBusString(''),
    'OverlayIconPixmap': DBusArray(DBusSignature('(iiay)'), []),
    'AttentionIconName': DBusString(''),
    'AttentionIconPixmap': DBusArray(DBusSignature('(iiay)'), []),
    'AttentionMovieName': DBusString(''),
    'ToolTip': DBusStruct([
      DBusString(_iconName),
      DBusArray(DBusSignature('(iiay)'), []),
      DBusString('MeshDesk'),
      DBusString('MeshDesk 键鼠共享'),
    ]),
    'ItemIsMenu': DBusBoolean(false),
    'Menu': DBusObjectPath('/Menu'),
    'WindowId': DBusInt32(0),
  };

  @override
  List<DBusIntrospectInterface> introspect() => [
    DBusIntrospectInterface(
      _itemInterface,
      methods: [
        DBusIntrospectMethod(
          'Activate',
          args: [
            DBusIntrospectArgument(DBusSignature('i'), DBusArgumentDirection.in_, name: 'x'),
            DBusIntrospectArgument(DBusSignature('i'), DBusArgumentDirection.in_, name: 'y'),
          ],
        ),
        DBusIntrospectMethod(
          'SecondaryActivate',
          args: [
            DBusIntrospectArgument(DBusSignature('i'), DBusArgumentDirection.in_, name: 'x'),
            DBusIntrospectArgument(DBusSignature('i'), DBusArgumentDirection.in_, name: 'y'),
          ],
        ),
        DBusIntrospectMethod(
          'ContextMenu',
          args: [
            DBusIntrospectArgument(DBusSignature('i'), DBusArgumentDirection.in_, name: 'x'),
            DBusIntrospectArgument(DBusSignature('i'), DBusArgumentDirection.in_, name: 'y'),
          ],
        ),
        DBusIntrospectMethod(
          'Scroll',
          args: [
            DBusIntrospectArgument(DBusSignature('i'), DBusArgumentDirection.in_, name: 'delta'),
            DBusIntrospectArgument(DBusSignature('s'), DBusArgumentDirection.in_, name: 'orientation'),
          ],
        ),
      ],
      properties: [
        for (final entry in _properties().entries)
          DBusIntrospectProperty(
            entry.key,
            entry.value.signature,
            access: DBusPropertyAccess.read,
          ),
      ],
      signals: [
        DBusIntrospectSignal('NewTitle'),
        DBusIntrospectSignal('NewIcon'),
        DBusIntrospectSignal('NewAttentionIcon'),
        DBusIntrospectSignal('NewOverlayIcon'),
        DBusIntrospectSignal('NewToolTip'),
        DBusIntrospectSignal(
          'NewStatus',
          args: [
            DBusIntrospectArgument(DBusSignature('s'), DBusArgumentDirection.out, name: 'status'),
          ],
        ),
      ],
    ),
  ];

  @override
  Future<DBusMethodResponse> handleMethodCall(DBusMethodCall call) async {
    if (call.interface == null || call.interface == _itemInterface) {
      switch (call.name) {
        case 'Activate':
        case 'SecondaryActivate':
          unawaited(onActivate());
          return DBusMethodSuccessResponse();
        case 'ContextMenu':
        case 'Scroll':
          return DBusMethodSuccessResponse();
      }
    }
    return DBusMethodErrorResponse.unknownMethod();
  }

  @override
  Future<DBusMethodResponse> getProperty(
    String interface,
    String name,
  ) async {
    if (interface != _itemInterface) {
      return DBusMethodErrorResponse.unknownInterface();
    }
    final value = _properties()[name];
    if (value == null) {
      return DBusMethodErrorResponse.unknownProperty();
    }
    return DBusGetPropertyResponse(value);
  }

  @override
  Future<DBusMethodResponse> getAllProperties(String interface) async {
    if (interface != _itemInterface) {
      return DBusGetAllPropertiesResponse({});
    }
    return DBusGetAllPropertiesResponse(_properties());
  }
}

class _TrayMenu extends DBusObject {
  _TrayMenu({required this.onShow, required this.onQuit}) : super(_menuPath);

  final Future<void> Function() onShow;
  final Future<void> Function() onQuit;
  static const _revision = 1;

  DBusValue _item(int id, String label, {String type = 'standard'}) {
    return DBusVariant(
      DBusStruct([
        DBusInt32(id),
        DBusDict.stringVariant({
          'label': DBusString(label),
          'type': DBusString(type),
          'enabled': DBusBoolean(true),
          'visible': DBusBoolean(true),
        }),
        DBusArray(DBusSignature('v'), []),
      ]),
    );
  }

  @override
  List<DBusIntrospectInterface> introspect() => [
    DBusIntrospectInterface(
      _menuInterface,
      methods: [
        DBusIntrospectMethod(
          'GetLayout',
          args: [
            DBusIntrospectArgument(DBusSignature('i'), DBusArgumentDirection.in_, name: 'parentId'),
            DBusIntrospectArgument(DBusSignature('i'), DBusArgumentDirection.in_, name: 'recursionDepth'),
            DBusIntrospectArgument(DBusSignature('as'), DBusArgumentDirection.in_, name: 'propertyNames'),
          ],
        ),
        DBusIntrospectMethod(
          'GetGroupProperties',
          args: [
            DBusIntrospectArgument(DBusSignature('ai'), DBusArgumentDirection.in_, name: 'ids'),
            DBusIntrospectArgument(DBusSignature('as'), DBusArgumentDirection.in_, name: 'propertyNames'),
          ],
        ),
        DBusIntrospectMethod(
          'Event',
          args: [
            DBusIntrospectArgument(DBusSignature('i'), DBusArgumentDirection.in_, name: 'id'),
            DBusIntrospectArgument(DBusSignature('s'), DBusArgumentDirection.in_, name: 'eventId'),
            DBusIntrospectArgument(DBusSignature('v'), DBusArgumentDirection.in_, name: 'data'),
            DBusIntrospectArgument(DBusSignature('u'), DBusArgumentDirection.in_, name: 'timestamp'),
          ],
        ),
        DBusIntrospectMethod(
          'AboutToShow',
          args: [
            DBusIntrospectArgument(DBusSignature('i'), DBusArgumentDirection.in_, name: 'id'),
          ],
        ),
        DBusIntrospectMethod(
          'AboutToShowGroup',
          args: [
            DBusIntrospectArgument(DBusSignature('ai'), DBusArgumentDirection.in_, name: 'ids'),
          ],
        ),
      ],
      properties: [
        DBusIntrospectProperty('Version', DBusSignature('u'), access: DBusPropertyAccess.read),
        DBusIntrospectProperty('Status', DBusSignature('s'), access: DBusPropertyAccess.read),
        DBusIntrospectProperty('TextDirection', DBusSignature('s'), access: DBusPropertyAccess.read),
      ],
      signals: [
        DBusIntrospectSignal(
          'LayoutUpdated',
          args: [
            DBusIntrospectArgument(DBusSignature('u'), DBusArgumentDirection.out, name: 'revision'),
            DBusIntrospectArgument(DBusSignature('i'), DBusArgumentDirection.out, name: 'parent'),
          ],
        ),
      ],
    ),
  ];

  @override
  Future<DBusMethodResponse> handleMethodCall(DBusMethodCall call) async {
    if (call.interface != null && call.interface != _menuInterface) {
      return DBusMethodErrorResponse.unknownInterface();
    }
    switch (call.name) {
      case 'GetLayout':
        final children = [
          _item(1, '显示 MeshDesk'),
          _item(2, '', type: 'separator'),
          _item(3, '退出'),
        ];
        return DBusMethodSuccessResponse([
          DBusStruct([
            DBusUint32(_revision),
            DBusStruct([
              DBusInt32(0),
              DBusDict.stringVariant({}),
              DBusArray(DBusSignature('v'), children),
            ]),
          ]),
        ]);
      case 'GetGroupProperties':
        return DBusMethodSuccessResponse([
          DBusArray(DBusSignature('(ia{sv})'), []),
        ]);
      case 'Event':
        var id = 0;
        var eventId = '';
        if (call.values.isNotEmpty && call.values[0] is DBusInt32) {
          id = (call.values[0] as DBusInt32).value;
        }
        if (call.values.length > 1 && call.values[1] is DBusString) {
          eventId = (call.values[1] as DBusString).value;
        }
        if (eventId == 'clicked') {
          if (id == 1) {
            unawaited(onShow());
          } else if (id == 3) {
            unawaited(onQuit());
          }
        }
        return DBusMethodSuccessResponse();
      case 'AboutToShow':
        return DBusMethodSuccessResponse([DBusBoolean(false)]);
      case 'AboutToShowGroup':
        return DBusMethodSuccessResponse([
          DBusArray.int32([]),
          DBusArray.int32([]),
        ]);
    }
    return DBusMethodErrorResponse.unknownMethod();
  }

  @override
  Future<DBusMethodResponse> getProperty(
    String interface,
    String name,
  ) async {
    if (interface != _menuInterface) {
      return DBusMethodErrorResponse.unknownInterface();
    }
    switch (name) {
      case 'Version':
        return DBusGetPropertyResponse(DBusUint32(3));
      case 'Status':
        return DBusGetPropertyResponse(DBusString('normal'));
      case 'TextDirection':
        return DBusGetPropertyResponse(DBusString('ltr'));
    }
    return DBusMethodErrorResponse.unknownProperty();
  }

  @override
  Future<DBusMethodResponse> getAllProperties(String interface) async {
    if (interface != _menuInterface) {
      return DBusGetAllPropertiesResponse({});
    }
    return DBusGetAllPropertiesResponse({
      'Version': DBusUint32(3),
      'Status': DBusString('normal'),
      'TextDirection': DBusString('ltr'),
    });
  }
}
