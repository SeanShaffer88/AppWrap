/* Shared system preference; no installer commands or theme file IO. */
(() => {
  const root = document.documentElement;
  const dark = window.matchMedia('(prefers-color-scheme: dark)');
  let mode = 'system';

  function apply() {
    root.dataset.colorMode = mode === 'system' ? (dark.matches ? 'dark' : 'light') : mode;
  }

  function setMode(value) {
    mode = value === 'dark' || value === 'light' ? value : 'system';
    apply();
  }

  dark.addEventListener('change', apply);
  apply();
  function installerTheme(theme) {
    const style = !theme?.name || theme.name === 'minimal' ? 'minimal' : 'legacy';
    const mode = ['dark', 'light', 'system'].includes(theme?.mode) ? theme.mode : (style === 'minimal' ? 'dark' : 'system');
    return { style, mode, color: mode === 'system' ? (dark.matches ? 'dark' : 'light') : mode };
  }
  window.AppWrapTheme = Object.freeze({ setMode, installerTheme });
})();
