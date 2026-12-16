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

  /// 每个菜单项（含根节点 0）的完整属性表。
  ///
  /// GNOME AppIndicator 扩展会用 GetLayout 只取 id 和结构，标签、类型、
  /// 可用状态等全部通过 GetGroupProperties 获取，因此这里必须返回真实属性。
  Map<String, DBusValue> _propertiesFor(int id) {
    switch (id) {
      case 0:
        return {'children-display': DBusString('submenu')};
      case 1:
        return {
          'label': DBusString('显示 MeshDesk'),
          'type': DBusString('standard'),
          'enabled': DBusBoolean(true),
          'visible': DBusBoolean(true),
        };
      case 2:
        return {
          'label': DBusString(''),
          'type': DBusString('separator'),
          'enabled': DBusBoolean(true),
          'visible': DBusBoolean(true),
        };
      case 3:
        return {
          'label': DBusString('退出'),
          'type': DBusString('standard'),
          'enabled': DBusBoolean(true),
          'visible': DBusBoolean(true),
        };
      default:
        return const <String, DBusValue>{};
    }
  }

  static const _allIds = [0, 1, 2, 3];

  DBusValue _node(int id) {
    return DBusVariant(
      DBusStruct([
        DBusInt32(id),
        DBusDict.stringVariant(_propertiesFor(id)),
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
            DBusIntrospectArgument(DBusSignature('u'), DBusArgumentDirection.out, name: 'revision'),
            DBusIntrospectArgument(DBusSignature('(ia{sv}av)'), DBusArgumentDirection.out, name: 'layout'),
          ],
        ),
        DBusIntrospectMethod(
          'GetGroupProperties',
          args: [
            DBusIntrospectArgument(DBusSignature('ai'), DBusArgumentDirection.in_, name: 'ids'),
            DBusIntrospectArgument(DBusSignature('as'), DBusArgumentDirection.in_, name: 'propertyNames'),
            DBusIntrospectArgument(DBusSignature('a(ia{sv})'), DBusArgumentDirection.out, name: 'properties'),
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
            DBusIntrospectArgument(DBusSignature('b'), DBusArgumentDirection.out, name: 'needUpdate'),
          ],
        ),
        DBusIntrospectMethod(
          'AboutToShowGroup',
          args: [
            DBusIntrospectArgument(DBusSignature('ai'), DBusArgumentDirection.in_, name: 'ids'),
            DBusIntrospectArgument(DBusSignature('ai'), DBusArgumentDirection.out, name: 'updatesNeeded'),
            DBusIntrospectArgument(DBusSignature('ai'), DBusArgumentDirection.out, name: 'idErrors'),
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
        // 协议里 revision 与根布局是两个独立的 out 参数
        // （body 签名 (u(ia{sv}av))），不能包进同一个 DBusStruct。
        return DBusMethodSuccessResponse([
          DBusUint32(_revision),
          DBusStruct([
            DBusInt32(0),
            DBusDict.stringVariant(_propertiesFor(0)),
            DBusArray(DBusSignature('v'), [_node(1), _node(2), _node(3)]),
          ]),
        ]);
      case 'GetGroupProperties':
        var ids = <int>[];
        if (call.values.isNotEmpty && call.values[0] is DBusArray) {
          for (final value in (call.values[0] as DBusArray).children) {
            if (value is DBusInt32) {
              ids.add(value.value);
            }
          }
        }
        if (ids.isEmpty) {
          ids = List<int>.from(_allIds);
        }
        var filter = <String>{};
        if (call.values.length > 1 && call.values[1] is DBusArray) {
          for (final value in (call.values[1] as DBusArray).children) {
            if (value is DBusString) {
              filter.add(value.value);
            }
          }
        }
        final items = <DBusStruct>[];
        for (final id in ids) {
          final props = _propertiesFor(id);
          if (props.isEmpty) {
            continue;
          }
          final selected = filter.isEmpty
              ? props
              : {
                  for (final entry in props.entries)
                    if (filter.contains(entry.key)) entry.key: entry.value,
                };
          items.add(
            DBusStruct([DBusInt32(id), DBusDict.stringVariant(selected)]),
          );
        }
        return DBusMethodSuccessResponse([
          DBusArray(DBusSignature('(ia{sv})'), items),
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
