/**
 * AppWrap-only test input. These records model the wizard bridge, not an
 * installer/package; all names and paths are synthetic.
 */
export function localizedWizardFixture(seed) {
  if (!Number.isInteger(seed) || seed < 0 || seed > 65535) {
    throw new RangeError('fixture seed must be an integer from 0 to 65535');
  }
  const segments = [
    'Überprüfung der Installationskomponenten',
    'インストール構成の確認',
    'Sprawdzenie składników instalacji',
    'Contrôle des composants installés',
  ];
  const ordered = segments.map((_, index) => segments[(index + seed) % segments.length]);
  const stem = ordered.map((label) => label.replaceAll(' ', '')).join('');
  const count = 8 + (seed % 5);
  return {
    packageName: ordered[0] + ' — ' + ordered[1],
    description: ordered.join(' · ') + ' 実演用パッケージ 📦',
    destination: '{localappdata}/Programs/' + ordered[2] + '/' + stem,
    components: Array.from({ length: count }, (_, i) => ({
      id: 'localized-' + i,
      name: ordered[i % ordered.length] + ' № ' + (i + 1),
      description: ordered.join(' / '),
      default: false,
    })),
    shortcutNames: Array.from({ length: count }, (_, i) => 'Vérification — ' + stem + ' № ' + (i + 1)),
    startupName: 'Beim Anmelden starten — 自動起動 № ' + seed,
  };
}
