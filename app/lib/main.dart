import 'package:flutter/material.dart';

import 'home_page.dart';

void main() => runApp(const MeshDeskApp());

class MeshDeskApp extends StatelessWidget {
  const MeshDeskApp({super.key});

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'MeshDesk',
      debugShowCheckedModeBanner: false,
      theme: ThemeData(
        colorScheme: ColorScheme.fromSeed(seedColor: const Color(0xFF3D6DF2)),
        useMaterial3: true,
      ),
      home: const HomePage(),
    );
  }
}
