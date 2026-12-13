import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:cryptography/cryptography.dart'
    show SecretBoxAuthenticationError;
import 'package:file_picker/file_picker.dart' show FilePicker;
import 'package:file_selector/file_selector.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';

import 'account_dialog.dart';
import 'imports.dart';
import 'otp.dart';
import 'vault.dart';

const _background = Color(0xff11141b);
const _panel = Color(0xff191e28);
const _border = Color(0xff2b3443);
const _muted = Color(0xffa4afc2);
const _accent = Color(0xffadbcff);
const _onAccent = Color(0xff161e46);
const _sidebarWidth = 234.0;
const _wideBreakpoint = 820.0;

void main(List<String> arguments) {
  WidgetsFlutterBinding.ensureInitialized();
  runApp(
    AuthenticatorApp(vaultPath: arguments.isEmpty ? null : arguments.first),
  );
}

class AuthenticatorApp extends StatelessWidget {
  const AuthenticatorApp({super.key, this.vaultPath});
  final String? vaultPath;

  @override
  Widget build(BuildContext context) => MaterialApp(
    title: 'Portable Authenticator',
    debugShowCheckedModeBanner: false,
    theme: ThemeData(
      brightness: Brightness.dark,
      useMaterial3: true,
      scaffoldBackgroundColor: _background,
      colorScheme: const ColorScheme.dark(
        primary: _accent,
        onPrimary: _onAccent,
        secondaryContainer: Color(0xff29334f),
        onSecondaryContainer: _accent,
        surface: _panel,
        onSurface: Color(0xffeff2fa),
        onSurfaceVariant: _muted,
        outline: _border,
      ),
      snackBarTheme: SnackBarThemeData(
        behavior: SnackBarBehavior.floating,
        backgroundColor: const Color(0xff29334f),
        contentTextStyle: const TextStyle(color: Color(0xffeff2fa)),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(12)),
      ),
      inputDecorationTheme: InputDecorationTheme(
        filled: true,
        fillColor: _background,
        border: OutlineInputBorder(borderRadius: BorderRadius.circular(12)),
      ),
      filledButtonTheme: FilledButtonThemeData(
        style: FilledButton.styleFrom(
          padding: const EdgeInsets.symmetric(horizontal: 20, vertical: 16),
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(12),
          ),
        ),
      ),
      outlinedButtonTheme: OutlinedButtonThemeData(
        style: OutlinedButton.styleFrom(
          side: const BorderSide(color: _border),
          padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 14),
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(12),
          ),
        ),
      ),
    ),
    home: _Home(vaultPath: vaultPath),
  );
}

enum _Page { accounts, favorites, settings }

enum _AccountAction { edit, favorite, up, down, remove }

class _Home extends StatefulWidget {
  const _Home({this.vaultPath});
  final String? vaultPath;

  @override
  State<_Home> createState() => _HomeState();
}

class _HomeState extends State<_Home> {
  Vault? _vault;
  List<Account>? _accounts;
  bool _exists = false;
  bool _busy = false;
  // True while checking whether an existing vault opens without a password.
  bool _opening = true;
  String? _startupError;
  final _query = TextEditingController();
  final _clock = ValueNotifier(_seconds());
  late final _ticker = Timer.periodic(const Duration(milliseconds: 250), (_) {
    _clock.value = _seconds();
  });
  Timer? _clipboardTimer;
  String? _copiedCode;
  _Page _page = _Page.accounts;

  bool get _mobile => Platform.isAndroid || Platform.isIOS;

  static int _seconds() => DateTime.now().millisecondsSinceEpoch ~/ 1000;

  @override
  void initState() {
    super.initState();
    _ticker;
    _open();
  }

  @override
  void dispose() {
    _ticker.cancel();
    _clock.dispose();
    _query.dispose();
    _clipboardTimer?.cancel();
    unawaited(_clearClipboard());
    unawaited(_vault?.close());
    super.dispose();
  }

  Future<String> _defaultVaultPath() async {
    if (Platform.isWindows) {
      final directory = p.dirname(Platform.resolvedExecutable);
      if (await File(p.join(directory, 'portable.mode')).exists()) {
        return p.join(directory, 'authenticator.vault');
      }
    }
    return p.join(
      (await getApplicationSupportDirectory()).path,
      'authenticator.vault',
    );
  }

  Future<void> _open([String? selectedPath]) async {
    Vault? vault;
    try {
      final path =
          selectedPath ?? widget.vaultPath ?? await _defaultVaultPath();
      final candidate = File(p.normalize(p.absolute(path)));
      final absolute = await candidate.exists()
          ? await candidate.resolveSymbolicLinks()
          : candidate.path;
      final previous = _vault;
      if (previous != null &&
          (p.equals(absolute, previous.file.path) ||
              (await File(absolute).exists() &&
                  await previous.file.exists() &&
                  await FileSystemEntity.identical(
                    absolute,
                    previous.file.path,
                  )))) {
        return;
      }
      vault = Vault(File(absolute));
      final exists = await vault.open();
      if (!mounted) {
        await vault.close();
        return;
      }
      await previous?.close();
      if (!mounted) {
        await vault.close();
        return;
      }
      setState(() {
        _vault = vault;
        _exists = exists;
        _accounts = null;
        _opening = exists;
        _startupError = null;
      });
      if (exists) await _openWithoutPassword();
    } catch (_) {
      await vault?.close();
      const message =
          'Could not open the vault. Check the folder and close any other instance using it.';
      if (!mounted) return;
      if (_vault == null) {
        setState(() {
          _startupError = message;
          _opening = false;
        });
      } else {
        _notice(message);
      }
    }
  }

  /// Opens the current vault directly when it was saved without a password.
  Future<void> _openWithoutPassword() async {
    final vault = _vault;
    if (vault == null) return;
    if (!_opening) setState(() => _opening = true);
    try {
      bool needsPassword;
      try {
        needsPassword = await vault.needsPassword();
      } catch (_) {
        needsPassword = true;
      }
      if (needsPassword || !mounted || _vault != vault) return;
      final error = await _unlock('', nested: true);
      if (error != null && mounted) setState(() => _startupError = error);
    } finally {
      if (mounted && _vault == vault) setState(() => _opening = false);
    }
  }

  Future<void> _createWithoutPassword() async {
    final confirmed = await _confirm(
      'Continue without a password?',
      'Your codes will open without a password. Anyone who can use this '
          'device or copy the vault file can see them. You can set a password '
          'later in Vault settings.',
      'Continue',
    );
    if (!confirmed || !mounted) return;
    final error = await _unlock('');
    if (error != null) _notice(error);
  }

  Future<void> _chooseVault() => _run(() async {
    final directory = await getDirectoryPath(
      confirmButtonText: 'Open vault folder',
    );
    if (directory != null) {
      await _open(p.join(directory, 'authenticator.vault'));
    }
  }, 'Could not open the folder picker.');

  Future<String?> _unlock(String password, {bool nested = false}) async {
    if (_busy && !nested) return null;
    final owner = !_busy;
    if (owner) setState(() => _busy = true);
    try {
      if (_exists) {
        final accounts = await _vault!.unlock(password);
        if (mounted) setState(() => _accounts = accounts);
      } else {
        await _vault!.setPassword(password, []);
        if (mounted) {
          setState(() {
            _exists = true;
            _accounts = [];
          });
        }
      }
      return null;
    } on SecretBoxAuthenticationError {
      return 'Incorrect password or damaged vault.';
    } on FormatException catch (error) {
      return error.message.startsWith('Unsupported')
          ? error.message
          : 'The vault file is damaged.';
    } catch (_) {
      return 'Could not access the vault. Check the file and try again.';
    } finally {
      if (owner && mounted) setState(() => _busy = false);
    }
  }

  void _notice(String message) {
    if (!mounted) return;
    ScaffoldMessenger.of(context)
      ..hideCurrentSnackBar()
      ..showSnackBar(
        SnackBar(
          content: Text(message),
          margin: MediaQuery.sizeOf(context).width >= _wideBreakpoint
              ? const EdgeInsets.fromLTRB(_sidebarWidth + 20, 0, 20, 16)
              : const EdgeInsets.fromLTRB(16, 0, 16, 94),
        ),
      );
  }

  Future<void> _run(Future<void> Function() action, String failure) async {
    if (_busy || !mounted) return;
    setState(() => _busy = true);
    try {
      await action();
    } on FormatException catch (error) {
      _notice(error.message);
    } catch (_) {
      _notice(failure);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _save(List<Account> accounts) async {
    await _vault!.save(accounts);
    if (mounted) setState(() => _accounts = accounts);
  }

  void _lock() {
    _vault!.lock();
    _query.clear();
    _clipboardTimer?.cancel();
    unawaited(_clearClipboard());
    ScaffoldMessenger.of(context).hideCurrentSnackBar();
    setState(() {
      _accounts = null;
      _page = _Page.accounts;
    });
  }

  Future<void> _clearClipboard() async {
    final copied = _copiedCode;
    if (copied == null) return;
    try {
      final data = await Clipboard.getData(Clipboard.kTextPlain);
      if (data?.text == copied && _copiedCode == copied) {
        await Clipboard.setData(const ClipboardData(text: ''));
      }
    } on PlatformException {
      // Clipboard access may be restricted when the app is in the background.
    } finally {
      if (_copiedCode == copied) _copiedCode = null;
    }
  }

  Future<void> _copy(Account account) => _run(() async {
    final code = account.code(_seconds());
    if (account.kind == OtpKind.hotp) {
      if (account.counter == maxCounter) {
        throw const FormatException(
          'This account has reached its counter limit.',
        );
      }
      await _save([
        for (final item in _accounts!)
          if (item.id == account.id)
            item.update(counter: item.counter + 1)
          else
            item,
      ]);
    }
    await Clipboard.setData(ClipboardData(text: code));
    _copiedCode = code;
    _clipboardTimer?.cancel();
    _clipboardTimer = Timer(const Duration(seconds: 30), _clearClipboard);
    _notice('Code copied');
  }, 'Could not copy the code.');

  Future<void> _add([Account? account]) async {
    final result = await showDialog<List<Account>>(
      context: context,
      builder: (_) => AccountDialog(account: account),
    );
    if (result == null || !mounted) return;
    await _run(() async {
      if (account == null) {
        await _merge(result);
      } else {
        await _save([
          for (final item in _accounts!)
            if (item.id == account.id) result.single else item,
        ]);
      }
    }, 'Could not save your changes.');
  }

  Future<void> _merge(List<Account> incoming) async {
    final merged = [..._accounts!];
    // Match setup details without the HOTP counter, so reimporting can't rewind it.
    Object identity(Account a) =>
        (a.name, a.issuer, a.secret, a.kind, a.algorithm, a.digits, a.period);
    final known = merged.map(identity).toSet();
    final additions = incoming.where((a) => known.add(identity(a))).toList();
    if (additions.isEmpty) {
      _notice('These accounts are already in your vault.');
      return;
    }
    await _save([...merged, ...additions]);
    _notice(
      additions.length == 1
          ? 'Account added'
          : '${additions.length} accounts added',
    );
  }

  Future<void> _import() => _run(() async {
    final file = await openFile(
      acceptedTypeGroups: const [
        XTypeGroup(
          label: 'Setup links',
          extensions: ['txt'],
          uniformTypeIdentifiers: ['public.plain-text'],
        ),
      ],
    );
    if (file == null) return;
    if (await file.length() > 2 * 1024 * 1024) {
      throw const FormatException('Choose a text file under 2 MB.');
    }
    await _merge(readSetupLinks(await file.readAsString()));
  }, 'Could not import that file.');

  Future<void> _importBackup() => _run(() async {
    final file = await openFile();
    if (file == null || !mounted) return;
    if (await file.length() > 8 * 1024 * 1024) {
      throw const FormatException('Choose a vault backup under 8 MB.');
    }
    final data = await file.readAsString();
    if (!mounted) return;
    final accounts = Vault.opensWithoutPassword(data)
        ? await Vault.readBackup(data, '')
        : await showDialog<List<Account>>(
            context: context,
            barrierDismissible: false,
            builder: (context) => AlertDialog(
              title: const Text('Open encrypted backup'),
              content: SizedBox(
                width: 380,
                child: _PasswordForm(
                  newPassword: false,
                  action: 'Import accounts',
                  cancel: () => Navigator.pop(context),
                  submit: (password, _) async {
                    try {
                      final records = await Vault.readBackup(data, password);
                      if (context.mounted) Navigator.pop(context, records);
                      return null;
                    } on SecretBoxAuthenticationError {
                      return 'Incorrect password or damaged backup.';
                    } catch (_) {
                      return 'Could not read this vault backup.';
                    }
                  },
                ),
              ),
            ),
          );
    if (accounts != null) {
      await _merge([
        for (final account in accounts)
          Account.fromUri(account.toUri()).update(favorite: account.favorite),
      ]);
    }
  }, 'Could not import that backup.');

  Future<void> _export({required bool encrypted}) => _run(() async {
    if (!encrypted) {
      final confirmed = await _confirm(
        'Export setup links?',
        'Anyone who opens this text file can generate codes for these accounts.',
        'Export',
      );
      if (!confirmed) return;
    }
    final fileName = encrypted
        ? 'authenticator-backup.vault'
        : 'authenticator-accounts.txt';
    String setupLinks() => '${_accounts!.map((a) => a.toUri()).join('\n')}\n';
    final activeFile = _vault!.file;
    if (_mobile) {
      final location = await FilePicker.saveFile(
        fileName: fileName,
        bytes: encrypted
            ? await activeFile.readAsBytes()
            : utf8.encode(setupLinks()),
        mimeType: encrypted ? 'application/octet-stream' : 'text/plain',
      );
      if (location != null) {
        _notice(encrypted ? 'Encrypted backup saved' : 'Setup links exported');
      }
      return;
    }
    final location = await getSaveLocation(suggestedName: fileName);
    if (location == null) return;
    final path = location.path;
    if (p.equals(p.absolute(path), activeFile.absolute.path) ||
        (await File(path).exists() &&
            await FileSystemEntity.identical(path, activeFile.path)) ||
        p.equals(p.absolute(path), '${activeFile.absolute.path}.lock') ||
        p.equals(p.absolute(path), '${activeFile.absolute.path}.tmp')) {
      throw const FormatException('Choose a different file for the export.');
    }
    if (encrypted) {
      await activeFile.copy(path);
    } else {
      await File(path).writeAsString(setupLinks(), encoding: utf8, flush: true);
    }
    _notice(encrypted ? 'Encrypted backup saved' : 'Setup links exported');
  }, 'Could not save the export.');

  Future<bool> _confirm(String title, String detail, String action) async =>
      await showDialog<bool>(
        context: context,
        builder: (context) => AlertDialog(
          title: Text(title),
          content: Text(detail),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(context, false),
              child: const Text('Cancel'),
            ),
            FilledButton(
              onPressed: () => Navigator.pop(context, true),
              child: Text(action),
            ),
          ],
        ),
      ) ??
      false;

  Future<void> _changePassword() async {
    final protected = _vault!.isProtected;
    await showDialog<void>(
      context: context,
      barrierDismissible: false,
      builder: (context) => AlertDialog(
        title: Text(protected ? 'Change vault password' : 'Set vault password'),
        content: SizedBox(
          width: 380,
          child: _PasswordForm(
            newPassword: true,
            requireCurrent: protected,
            action: protected ? 'Update password' : 'Set password',
            cancel: () => Navigator.pop(context),
            submit: (password, current) async {
              try {
                if (protected) await _vault!.unlock(current!);
                await _vault!.setPassword(password, _accounts!);
                if (context.mounted) Navigator.pop(context);
                if (mounted) setState(() {});
                _notice(
                  protected ? 'Vault password updated' : 'Vault password set',
                );
                return null;
              } on SecretBoxAuthenticationError {
                return 'The current password is incorrect.';
              } catch (_) {
                return 'Could not change the vault password.';
              }
            },
          ),
        ),
      ),
    );
  }

  Future<void> _removePassword() async {
    await showDialog<void>(
      context: context,
      barrierDismissible: false,
      builder: (context) => AlertDialog(
        title: const Text('Remove vault password?'),
        content: SizedBox(
          width: 380,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              const Text(
                'Your codes will open without a password. Anyone who can use '
                'this device or copy the vault file can see them. Backups you '
                'save afterwards also open without a password.',
                style: TextStyle(color: _muted, height: 1.5),
              ),
              const SizedBox(height: 18),
              _PasswordForm(
                newPassword: false,
                action: 'Remove password',
                cancel: () => Navigator.pop(context),
                submit: (password, _) async {
                  try {
                    await _vault!.unlock(password);
                    await _vault!.setPassword('', _accounts!);
                    if (context.mounted) Navigator.pop(context);
                    if (mounted) setState(() {});
                    _notice('Vault password removed');
                    return null;
                  } on SecretBoxAuthenticationError {
                    return 'The password is incorrect.';
                  } catch (_) {
                    return 'Could not remove the vault password.';
                  }
                },
              ),
            ],
          ),
        ),
      ),
    );
  }

  Future<void> _accountAction(Account account, _AccountAction action) async {
    if (action == _AccountAction.edit) {
      await _add(account);
      return;
    }
    await _run(() async {
      final updated = [..._accounts!];
      final index = updated.indexWhere((item) => item.id == account.id);
      switch (action) {
        case _AccountAction.favorite:
          updated[index] = account.update(favorite: !account.favorite);
        case _AccountAction.up:
          updated.insert(index - 1, updated.removeAt(index));
        case _AccountAction.down:
          updated.insert(index + 1, updated.removeAt(index));
        case _AccountAction.remove:
          if (!await _confirm(
            'Remove ${account.name}?',
            'The account and its setup key will be deleted from this vault.',
            'Remove',
          )) {
            return;
          }
          updated.removeAt(index);
        case _AccountAction.edit:
          return;
      }
      await _save(updated);
    }, 'Could not save your changes.');
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    body: SafeArea(child: _accounts == null ? _entry() : _workspace()),
  );

  Widget _entry() {
    final error = _startupError;
    return Center(
      child: SingleChildScrollView(
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 450),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                const Center(child: _Brand()),
                const SizedBox(height: 32),
                _Surface(
                  child: Padding(
                    padding: const EdgeInsets.all(28),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        Icon(
                          _exists
                              ? Icons.lock_outline_rounded
                              : Icons.shield_outlined,
                          color: _accent,
                          size: 36,
                        ),
                        const SizedBox(height: 18),
                        Text(
                          _opening
                              ? 'Opening your vault'
                              : _exists
                              ? 'Unlock your vault'
                              : 'Create your vault',
                          textAlign: TextAlign.center,
                          style: const TextStyle(
                            fontSize: 28,
                            fontWeight: FontWeight.w700,
                          ),
                        ),
                        const SizedBox(height: 10),
                        Text(
                          error ??
                              (_opening
                                  ? 'Loading your accounts.'
                                  : _exists
                                  ? 'Enter your vault password to access your codes.'
                                  : 'Keep your two-factor codes in an encrypted vault on this device.'),
                          textAlign: TextAlign.center,
                          style: const TextStyle(color: _muted, height: 1.5),
                        ),
                        const SizedBox(height: 24),
                        if (error != null)
                          OutlinedButton(
                            onPressed: _busy
                                ? null
                                : () {
                                    setState(() => _startupError = null);
                                    _vault == null
                                        ? _open()
                                        : _openWithoutPassword();
                                  },
                            child: const Text('Try again'),
                          )
                        else if (_vault == null || _opening)
                          const Center(child: CircularProgressIndicator())
                        else
                          _PasswordForm(
                            key: ValueKey(_vault!.file.path),
                            newPassword: !_exists,
                            action: _exists ? 'Unlock vault' : 'Create vault',
                            submit: (password, _) => _unlock(password),
                          ),
                        if (error == null && _vault != null && !_exists) ...[
                          const SizedBox(height: 8),
                          TextButton(
                            onPressed: _busy ? null : _createWithoutPassword,
                            child: const Text('Continue without password'),
                          ),
                        ],
                        if (!_mobile && (_vault != null || error != null)) ...[
                          const SizedBox(height: 8),
                          TextButton.icon(
                            onPressed: _busy ? null : _chooseVault,
                            icon: const Icon(
                              Icons.folder_open_outlined,
                              size: 18,
                            ),
                            label: const Text('Choose vault folder'),
                          ),
                        ],
                      ],
                    ),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _workspace() => LayoutBuilder(
    builder: (context, constraints) {
      final wide = constraints.maxWidth >= _wideBreakpoint;
      final body = _page == _Page.settings ? _settings() : _accountsPage(wide);
      return wide
          ? Row(
              children: [
                _sidebar(),
                Expanded(child: body),
              ],
            )
          : Column(
              children: [
                Expanded(child: body),
                NavigationBar(
                  selectedIndex: _page.index,
                  onDestinationSelected: (index) =>
                      setState(() => _page = _Page.values[index]),
                  destinations: const [
                    NavigationDestination(
                      icon: Icon(Icons.grid_view_rounded),
                      label: 'Accounts',
                    ),
                    NavigationDestination(
                      icon: Icon(Icons.star_outline_rounded),
                      label: 'Favorites',
                    ),
                    NavigationDestination(
                      icon: Icon(Icons.settings_outlined),
                      label: 'Vault',
                    ),
                  ],
                ),
              ],
            );
    },
  );

  Widget _sidebar() => Container(
    width: _sidebarWidth,
    decoration: const BoxDecoration(
      color: Color(0xff151923),
      border: Border(right: BorderSide(color: _border)),
    ),
    padding: const EdgeInsets.fromLTRB(17, 26, 17, 18),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const Padding(
          padding: EdgeInsets.symmetric(horizontal: 7),
          child: _Brand(),
        ),
        const SizedBox(height: 38),
        _nav(_Page.accounts, Icons.grid_view_rounded, 'All accounts'),
        const SizedBox(height: 5),
        _nav(_Page.favorites, Icons.star_outline_rounded, 'Favorites'),
        const SizedBox(height: 5),
        _nav(_Page.settings, Icons.settings_outlined, 'Vault settings'),
        const Spacer(),
        if (_vault!.isProtected) ...[
          const Divider(color: _border),
          const SizedBox(height: 8),
          OutlinedButton.icon(
            onPressed: _busy ? null : _lock,
            icon: const Icon(Icons.lock_outline_rounded, size: 18),
            label: const Text('Lock vault'),
          ),
        ],
      ],
    ),
  );

  Widget _nav(_Page page, IconData icon, String label) {
    final selected = _page == page;
    return Material(
      color: selected ? const Color(0xff252d46) : Colors.transparent,
      borderRadius: BorderRadius.circular(10),
      child: InkWell(
        borderRadius: BorderRadius.circular(10),
        onTap: () => setState(() => _page = page),
        child: Padding(
          padding: const EdgeInsets.all(13),
          child: Row(
            children: [
              Icon(icon, size: 20, color: selected ? _accent : _muted),
              const SizedBox(width: 12),
              Text(
                label,
                style: TextStyle(
                  color: selected ? _accent : _muted,
                  fontWeight: selected ? FontWeight.w700 : FontWeight.w500,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _accountsPage(bool wide) {
    final query = _query.text.trim().toLowerCase();
    final favorites = _page == _Page.favorites;
    final accounts = _accounts!
        .where(
          (account) =>
              (!favorites || account.favorite) &&
              '${account.name} ${account.issuer}'.toLowerCase().contains(query),
        )
        .toList();
    final newAccount = FilledButton.icon(
      onPressed: _busy ? null : () => _add(),
      icon: const Icon(Icons.add_rounded),
      label: const Text('Add account'),
    );
    final heading = _heading(
      favorites ? 'Favorites' : 'All accounts',
      '${accounts.length} ${accounts.length == 1 ? 'account' : 'accounts'}',
    );

    return _scrollPage([
      if (wide)
        Row(
          children: [
            Expanded(child: heading),
            newAccount,
          ],
        )
      else
        Wrap(
          spacing: 20,
          runSpacing: 14,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [heading, newAccount],
        ),
      const SizedBox(height: 26),
      TextField(
        controller: _query,
        onChanged: (_) => setState(() {}),
        decoration: InputDecoration(
          hintText: 'Search by account or issuer',
          prefixIcon: const Icon(Icons.search_rounded),
          suffixIcon: query.isEmpty
              ? null
              : IconButton(
                  tooltip: 'Clear search',
                  icon: const Icon(Icons.close),
                  onPressed: () => setState(_query.clear),
                ),
        ),
      ),
      const SizedBox(height: 18),
      if (accounts.isEmpty)
        _Surface(
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 24, vertical: 46),
            child: Column(
              children: [
                Container(
                  width: 62,
                  height: 62,
                  decoration: BoxDecoration(
                    color: const Color(0xff252d46),
                    borderRadius: BorderRadius.circular(18),
                  ),
                  child: Icon(
                    query.isNotEmpty
                        ? Icons.search_off_rounded
                        : favorites
                        ? Icons.star_outline_rounded
                        : Icons.key_rounded,
                    color: _accent,
                    size: 30,
                  ),
                ),
                const SizedBox(height: 18),
                Text(
                  query.isNotEmpty
                      ? 'No matching accounts'
                      : favorites
                      ? 'No favorites yet'
                      : 'Add your first account',
                  textAlign: TextAlign.center,
                  style: const TextStyle(
                    fontSize: 21,
                    fontWeight: FontWeight.w700,
                  ),
                ),
                const SizedBox(height: 8),
                Text(
                  query.isNotEmpty
                      ? 'Try another account name or issuer.'
                      : favorites
                      ? 'Star an account to find it here.'
                      : 'Use a setup key, link, or QR image.',
                  textAlign: TextAlign.center,
                  style: const TextStyle(color: _muted),
                ),
                if (!favorites && query.isEmpty) ...[
                  const SizedBox(height: 18),
                  OutlinedButton.icon(
                    onPressed: _busy ? null : _import,
                    icon: const Icon(Icons.file_upload_outlined, size: 18),
                    label: const Text('Import setup links'),
                  ),
                ],
              ],
            ),
          ),
        )
      else
        LayoutBuilder(
          builder: (context, constraints) {
            final columns = constraints.maxWidth >= 700 ? 2 : 1;
            final width = (constraints.maxWidth - 14 * (columns - 1)) / columns;
            return Wrap(
              spacing: 14,
              runSpacing: 14,
              children: [
                for (final account in accounts)
                  SizedBox(
                    key: ValueKey(account.id),
                    width: width,
                    child: _AccountCard(
                      account: account,
                      clock: _clock,
                      enabled: !_busy,
                      canMoveUp: _accounts!.first.id != account.id,
                      canMoveDown: _accounts!.last.id != account.id,
                      copy: () => _copy(account),
                      action: (action) => _accountAction(account, action),
                    ),
                  ),
              ],
            );
          },
        ),
    ]);
  }

  Widget _settings() => _scrollPage([
    _heading('Vault settings', 'Back up and protect your accounts'),
    const SizedBox(height: 26),
    _Surface(
      child: Column(
        children: [
          _setting(
            Icons.file_upload_outlined,
            'Import setup links',
            'Add accounts from a text file.',
            _import,
          ),
          const Divider(height: 1, color: _border),
          _setting(
            Icons.settings_backup_restore_rounded,
            'Import encrypted backup',
            'Add accounts from a vault backup.',
            _importBackup,
          ),
          const Divider(height: 1, color: _border),
          _setting(
            Icons.archive_outlined,
            'Save encrypted backup',
            _vault!.isProtected
                ? 'Copy the vault file. Your current password opens the copy.'
                : 'Copy the vault file. The copy opens without a password.',
            () => _export(encrypted: true),
          ),
          const Divider(height: 1, color: _border),
          _setting(
            Icons.download_rounded,
            'Export setup links',
            'Create an unencrypted text file for moving to another authenticator.',
            _accounts!.isEmpty ? null : () => _export(encrypted: false),
          ),
        ],
      ),
    ),
    const SizedBox(height: 18),
    _Surface(
      child: Column(
        children: [
          if (_vault!.isProtected) ...[
            _setting(
              Icons.key_rounded,
              'Change vault password',
              'Protect this vault with a new password.',
              _changePassword,
            ),
            const Divider(height: 1, color: _border),
            _setting(
              Icons.no_encryption_outlined,
              'Remove vault password',
              'Open your codes without a password.',
              _removePassword,
            ),
            const Divider(height: 1, color: _border),
            _setting(
              Icons.lock_outline_rounded,
              'Lock vault',
              'Hide your codes and require your password.',
              _lock,
            ),
          ] else
            _setting(
              Icons.key_rounded,
              'Set vault password',
              'This vault opens without a password. Add one to protect your codes.',
              _changePassword,
            ),
        ],
      ),
    ),
    const SizedBox(height: 18),
    _Surface(
      child: ListTile(
        leading: const Icon(Icons.folder_outlined, color: _accent),
        contentPadding: const EdgeInsets.symmetric(
          horizontal: 20,
          vertical: 10,
        ),
        title: const Text('Vault file'),
        subtitle: SelectableText(
          _vault!.file.path,
          style: const TextStyle(color: _muted),
        ),
      ),
    ),
  ]);

  Widget _setting(
    IconData icon,
    String title,
    String subtitle,
    VoidCallback? action,
  ) => ListTile(
    enabled: !_busy && action != null,
    onTap: _busy ? null : action,
    contentPadding: const EdgeInsets.symmetric(horizontal: 20, vertical: 9),
    leading: Icon(icon, color: _accent),
    title: Text(title),
    subtitle: Text(subtitle),
    trailing: const Icon(Icons.chevron_right_rounded),
  );

  Widget _heading(String title, String subtitle) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      Text(
        title,
        style: const TextStyle(
          fontSize: 34,
          letterSpacing: -1.2,
          fontWeight: FontWeight.w700,
        ),
      ),
      const SizedBox(height: 5),
      Text(subtitle, style: const TextStyle(color: _muted)),
    ],
  );

  Widget _scrollPage(List<Widget> children) => LayoutBuilder(
    builder: (context, constraints) {
      final padding = constraints.maxWidth >= 700 ? 36.0 : 20.0;
      return ListView(
        padding: EdgeInsets.fromLTRB(padding, 30, padding, 28),
        children: [
          Align(
            alignment: Alignment.topCenter,
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 1060),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: children,
              ),
            ),
          ),
        ],
      );
    },
  );
}

class _Brand extends StatelessWidget {
  const _Brand();

  @override
  Widget build(BuildContext context) => Row(
    mainAxisSize: MainAxisSize.min,
    children: [
      Image.asset(
        'assets/app_icon.png',
        width: 44,
        height: 44,
        excludeFromSemantics: true,
      ),
      const SizedBox(width: 8),
      const Text(
        'Portable\nAuthenticator',
        style: TextStyle(
          fontSize: 16,
          height: 1.13,
          letterSpacing: -0.3,
          fontWeight: FontWeight.w700,
        ),
      ),
    ],
  );
}

class _Surface extends StatelessWidget {
  const _Surface({required this.child});
  final Widget child;

  @override
  Widget build(BuildContext context) => DecoratedBox(
    decoration: BoxDecoration(
      color: _panel,
      border: Border.all(color: _border),
      borderRadius: BorderRadius.circular(18),
    ),
    child: child,
  );
}

class _AccountCard extends StatelessWidget {
  const _AccountCard({
    required this.account,
    required this.clock,
    required this.enabled,
    required this.canMoveUp,
    required this.canMoveDown,
    required this.copy,
    required this.action,
  });
  final Account account;
  final ValueNotifier<int> clock;
  final bool enabled, canMoveUp, canMoveDown;
  final VoidCallback copy;
  final ValueChanged<_AccountAction> action;

  @override
  Widget build(BuildContext context) {
    final brand = account.issuer.isEmpty ? account.name : account.issuer;
    const colors = [
      Color(0xffadbcff),
      Color(0xff8ad9c2),
      Color(0xffe6adf5),
      Color(0xffffc79f),
    ];
    final color =
        colors[brand.toLowerCase().codeUnits.fold(0, (a, b) => a + b) %
            colors.length];
    final timed = account.kind == OtpKind.totp;
    return _Surface(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(16, 14, 14, 15),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Container(
                  width: 42,
                  height: 42,
                  alignment: Alignment.center,
                  decoration: BoxDecoration(
                    color: color.withValues(alpha: .13),
                    borderRadius: BorderRadius.circular(12),
                  ),
                  child: Text(
                    String.fromCharCode(brand.runes.first).toUpperCase(),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      color: color,
                      fontSize: 19,
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                ),
                const SizedBox(width: 11),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        brand,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(
                          fontSize: 15,
                          fontWeight: FontWeight.w700,
                        ),
                      ),
                      Text(
                        account.issuer.isEmpty
                            ? account.kind.name.toUpperCase()
                            : account.name,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(fontSize: 12, color: _muted),
                      ),
                    ],
                  ),
                ),
                if (account.favorite)
                  const Icon(
                    Icons.star_rounded,
                    color: _accent,
                    size: 18,
                    semanticLabel: 'Favorite',
                  ),
                PopupMenuButton<_AccountAction>(
                  enabled: enabled,
                  tooltip: 'Manage ${account.name}',
                  onSelected: action,
                  itemBuilder: (_) => [
                    const PopupMenuItem(
                      value: _AccountAction.edit,
                      child: Text('Edit account'),
                    ),
                    PopupMenuItem(
                      value: _AccountAction.favorite,
                      child: Text(
                        account.favorite
                            ? 'Remove from favorites'
                            : 'Add to favorites',
                      ),
                    ),
                    PopupMenuItem(
                      value: _AccountAction.up,
                      enabled: canMoveUp,
                      child: const Text('Move up'),
                    ),
                    PopupMenuItem(
                      value: _AccountAction.down,
                      enabled: canMoveDown,
                      child: const Text('Move down'),
                    ),
                    const PopupMenuItem(
                      value: _AccountAction.remove,
                      child: Text('Remove account'),
                    ),
                  ],
                ),
              ],
            ),
            const SizedBox(height: 18),
            ValueListenableBuilder<int>(
              valueListenable: clock,
              builder: (_, now, _) {
                final remaining = account.period - now % account.period;
                final progressColor = remaining <= 5
                    ? const Color(0xffffb1a0)
                    : color;
                final code = timed ? account.code(now) : '';
                final split = (code.length + 1) ~/ 2;
                return Column(
                  children: [
                    Row(
                      children: [
                        Expanded(
                          child: timed
                              ? FittedBox(
                                  fit: BoxFit.scaleDown,
                                  alignment: Alignment.centerLeft,
                                  child: Text(
                                    '${code.substring(0, split)} ${code.substring(split)}',
                                    semanticsLabel:
                                        'Code ${code.split('').join(' ')}',
                                    style: const TextStyle(
                                      fontSize: 32,
                                      letterSpacing: 2,
                                      fontWeight: FontWeight.w700,
                                      fontFeatures: [
                                        FontFeature.tabularFigures(),
                                      ],
                                    ),
                                  ),
                                )
                              : Text(
                                  'Counter ${account.counter}',
                                  overflow: TextOverflow.ellipsis,
                                  style: const TextStyle(
                                    fontSize: 16,
                                    fontWeight: FontWeight.w600,
                                  ),
                                ),
                        ),
                        if (timed)
                          Text(
                            '${remaining}s',
                            style: TextStyle(
                              color: progressColor,
                              fontFeatures: const [
                                FontFeature.tabularFigures(),
                              ],
                            ),
                          ),
                        const SizedBox(width: 6),
                        IconButton.filledTonal(
                          onPressed: enabled ? copy : null,
                          tooltip: timed
                              ? 'Copy code'
                              : 'Generate and copy next code',
                          icon: Icon(
                            timed
                                ? Icons.content_copy_rounded
                                : Icons.refresh_rounded,
                            size: 19,
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 10),
                    if (timed)
                      LinearProgressIndicator(
                        value: remaining / account.period,
                        color: progressColor,
                        backgroundColor: _border,
                        borderRadius: BorderRadius.circular(8),
                        minHeight: 3,
                        semanticsLabel: 'Time remaining',
                        semanticsValue: '$remaining seconds',
                      ),
                  ],
                );
              },
            ),
          ],
        ),
      ),
    );
  }
}

class _PasswordForm extends StatefulWidget {
  const _PasswordForm({
    super.key,
    required this.newPassword,
    required this.action,
    required this.submit,
    this.requireCurrent = false,
    this.cancel,
  });

  final bool newPassword, requireCurrent;
  final String action;
  final VoidCallback? cancel;
  final Future<String?> Function(String password, String? current) submit;

  @override
  State<_PasswordForm> createState() => _PasswordFormState();
}

class _PasswordFormState extends State<_PasswordForm> {
  final _password = TextEditingController();
  final _confirm = TextEditingController();
  final _current = TextEditingController();
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _password.dispose();
    _confirm.dispose();
    _current.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    if (_busy) return;
    final password = _password.text;
    String? error;
    if (password.isEmpty || (widget.requireCurrent && _current.text.isEmpty)) {
      error = 'Enter your password.';
    } else if (widget.newPassword && password.runes.length < 8) {
      error = 'Use at least eight characters.';
    } else if (widget.newPassword && password != _confirm.text) {
      error = 'The passwords do not match.';
    }
    if (error != null) {
      setState(() => _error = error);
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    final result = await widget.submit(
      password,
      widget.requireCurrent ? _current.text : null,
    );
    if (mounted) {
      setState(() {
        _busy = false;
        _error = result;
      });
    }
  }

  Widget _field(
    TextEditingController controller,
    String label, {
    required bool last,
  }) => TextField(
    controller: controller,
    obscureText: true,
    enabled: !_busy,
    autocorrect: false,
    enableSuggestions: false,
    textInputAction: last ? TextInputAction.done : TextInputAction.next,
    onSubmitted: last ? (_) => _submit() : null,
    decoration: InputDecoration(labelText: label),
  );

  @override
  Widget build(BuildContext context) => PopScope(
    canPop: !_busy,
    child: SingleChildScrollView(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (widget.requireCurrent) ...[
            _field(_current, 'Current password', last: false),
            const SizedBox(height: 12),
          ],
          _field(
            _password,
            widget.requireCurrent ? 'New password' : 'Vault password',
            last: !widget.newPassword,
          ),
          if (widget.newPassword) ...[
            const SizedBox(height: 12),
            _field(_confirm, 'Confirm password', last: true),
          ],
          if (_error != null)
            Padding(
              padding: const EdgeInsets.only(top: 12),
              child: Text(
                _error!,
                style: TextStyle(color: Theme.of(context).colorScheme.error),
              ),
            ),
          const SizedBox(height: 18),
          FilledButton(
            onPressed: _busy ? null : _submit,
            child: _busy
                ? const SizedBox(
                    width: 19,
                    height: 19,
                    child: CircularProgressIndicator(strokeWidth: 2),
                  )
                : Text(widget.action),
          ),
          if (widget.cancel != null)
            TextButton(
              onPressed: _busy ? null : widget.cancel,
              child: const Text('Cancel'),
            ),
        ],
      ),
    ),
  );
}
