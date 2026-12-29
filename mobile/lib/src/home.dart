// Keep compatibility with Flutter releases before Material UI was split out.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import 'sftp/workspace.dart';
import 'vnc/connect_page.dart';

/// VNC first, SFTP one tap away. Both stay alive while the other is shown.
class Home extends StatefulWidget {
  const Home({super.key});

  @override
  State<Home> createState() => _HomeState();
}

class _HomeState extends State<Home> {
  int _tab = 0;

  @override
  Widget build(BuildContext context) => Scaffold(
    body: IndexedStack(
      index: _tab,
      children: [
        VncConnectPage(onLink: () => setState(() => _tab = 0)),
        const SftpWorkspace(),
      ],
    ),
    bottomNavigationBar: NavigationBar(
      selectedIndex: _tab,
      onDestinationSelected: (tab) {
        FocusScope.of(context).unfocus();
        setState(() => _tab = tab);
      },
      destinations: const [
        NavigationDestination(
          icon: Icon(Icons.desktop_windows_outlined),
          selectedIcon: Icon(Icons.desktop_windows),
          label: 'VNC',
        ),
        NavigationDestination(
          icon: Icon(Icons.folder_outlined),
          selectedIcon: Icon(Icons.folder),
          label: 'SFTP',
        ),
      ],
    ),
  );
}
