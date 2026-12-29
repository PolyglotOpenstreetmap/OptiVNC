/// A VNC server address, as typed in the host field or read from a link.
typedef VncAddress = ({String host, int? port});

/// Parse `vnc://host[:port]`; anything after the host is ignored, and so is
/// userinfo: links never supply a password. Follows `src/launch.rs`.
VncAddress? parseVncLink(String link) {
  final text = link.trim();
  const scheme = 'vnc://';
  if (text.length < scheme.length ||
      text.substring(0, scheme.length).toLowerCase() != scheme) {
    return null;
  }
  final authority = text.substring(scheme.length).split(RegExp('[/?#]')).first;
  final address = parseAddress(
    authority.substring(authority.lastIndexOf('@') + 1),
  );
  if (address == null) return null;
  final String host;
  try {
    host = Uri.decodeComponent(address.host).trim();
  } on ArgumentError {
    return null;
  } on FormatException {
    return null; // not UTF-8
  }
  return host.isEmpty ? null : (host: host, port: address.port);
}

/// Parse `host`, `host:port`, `[ipv6]:port` or a bare IPv6 address. Null for
/// an empty host or a port outside 1 to 65535.
VncAddress? parseAddress(String text) {
  final input = text.trim();
  var host = input;
  String? port;
  if (input.startsWith('[')) {
    final end = input.indexOf(']');
    if (end < 0) return null;
    host = input.substring(1, end);
    final tail = input.substring(end + 1);
    if (tail.isNotEmpty && !tail.startsWith(':')) return null;
    if (tail.length > 1) port = tail.substring(1);
  } else if (':'.allMatches(input).length == 1) {
    final colon = input.indexOf(':');
    host = input.substring(0, colon);
    final tail = input.substring(colon + 1);
    if (tail.isNotEmpty) port = tail;
  }
  if (host.trim().isEmpty) return null;
  if (port == null) return (host: host.trim(), port: null);
  final number = RegExp(r'^\d{1,5}$').hasMatch(port) ? int.parse(port) : 0;
  if (number < 1 || number > 65535) return null;
  return (host: host.trim(), port: number);
}
