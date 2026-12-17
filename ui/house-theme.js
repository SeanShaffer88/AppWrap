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
  window.AppWrapTheme = Object.freeze({ setMode });
})();
