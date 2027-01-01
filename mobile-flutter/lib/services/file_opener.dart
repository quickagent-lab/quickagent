import 'dart:io';
import 'package:flutter/foundation.dart';
import 'package:open_filex/open_filex.dart';

/// Opens downloaded PDF / Word / Excel / PPT files with external mobile/OS apps
/// (WPS, Apple QuickLook, Office, etc.), while `.md` files use our built-in Markdown reader.
class ExternalFileOpener {
  static Future<String?> openExternal(String localPath) async {
    if (kIsWeb) {
      return '当前为浏览器预览模式，在手机 / Windows 原生端将直接唤起 WPS 或系统应用打开';
    }
    if (!await File(localPath).exists()) {
      return '本地缓存文件不存在，请重新下载';
    }
    final res = await OpenFilex.open(localPath);
    if (res.type != ResultType.done) {
      return res.message.isNotEmpty ? res.message : '未找到可打开此文件的系统应用';
    }
    return null;
  }
}
