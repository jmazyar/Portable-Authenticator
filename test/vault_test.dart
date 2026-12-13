import 'dart:convert';
import 'dart:io';

import 'package:cryptography/cryptography.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:portable_authenticator/otp.dart';
import 'package:portable_authenticator/vault.dart';

void main() {
  test('persists encrypted accounts, rejects wrong passwords and rotates passwords', () async {
    final directory = await Directory.systemTemp.createTemp(
      'authenticator-test-',
    );
    addTearDown(() => directory.delete(recursive: true));
    final file = File('${directory.path}/test.vault');
    final vault = Vault(file);
    addTearDown(vault.close);
    expect(await vault.open(), isFalse);
    await vault.setPassword('old password', []);
    final account = Account(
      name: 'Private account',
      secret: 'JBSWY3DP',
      kind: OtpKind.hotp,
      counter: 7,
      favorite: true,
    );
    await vault.save([account]);
    final backup = await file.readAsString();
    expect(backup, isNot(contains(account.secret)));
    final restored = await Vault.readBackup(backup, 'old password');
    expect(restored.single.toJson(), account.toJson());
    await vault.close();

    final reopened = Vault(file);
    addTearDown(reopened.close);
    expect(await reopened.open(), isTrue);
    await expectLater(
      reopened.unlock('wrong password'),
      throwsA(isA<SecretBoxAuthenticationError>()),
    );
    final accounts = await reopened.unlock('old password');
    expect(accounts.single.toJson(), account.toJson());
    await reopened.setPassword('new password', accounts);
    reopened.lock();
    await expectLater(
      reopened.unlock('old password'),
      throwsA(isA<SecretBoxAuthenticationError>()),
    );
    expect((await reopened.unlock('new password')).single.counter, 7);
  }, timeout: const Timeout(Duration(minutes: 2)));

  test('opens vaults without a password and can add or remove one', () async {
    final directory = await Directory.systemTemp.createTemp(
      'authenticator-test-',
    );
    addTearDown(() => directory.delete(recursive: true));
    final file = File('${directory.path}/open.vault');
    final vault = Vault(file);
    addTearDown(vault.close);
    expect(await vault.open(), isFalse);
    await vault.setPassword('', []);
    expect(vault.isProtected, isFalse);
    final account = Account(name: 'Open account', secret: 'JBSWY3DP');
    await vault.save([account]);
    final data = await file.readAsString();
    expect(data, isNot(contains(account.secret)));
    expect(Vault.opensWithoutPassword(data), isTrue);
    expect(jsonDecode(data)['rounds'], 1);
    expect(await vault.needsPassword(), isFalse);
    expect((await Vault.readBackup(data, '')).single.name, account.name);

    vault.lock();
    final accounts = await vault.unlock('');
    expect(vault.isProtected, isFalse);
    await vault.setPassword('a password', accounts);
    expect(vault.isProtected, isTrue);
    expect(await vault.needsPassword(), isTrue);
    vault.lock();
    await expectLater(
      vault.unlock(''),
      throwsA(isA<SecretBoxAuthenticationError>()),
    );
    await vault.setPassword('', await vault.unlock('a password'));
    expect(await vault.needsPassword(), isFalse);
    vault.lock();
    expect((await vault.unlock('')).single.name, account.name);
    expect(vault.isProtected, isFalse);
  }, timeout: const Timeout(Duration(minutes: 2)));
}
