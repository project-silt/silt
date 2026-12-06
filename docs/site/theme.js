(() => {
  "use strict";

  const key = "silt.appearance";
  const root = document.documentElement;
  const system = matchMedia("(prefers-color-scheme: dark)");
  const reducedMotion = matchMedia("(prefers-reduced-motion: reduce)");
  const toolbar = document.querySelector('meta[name="theme-color"]');
  let preference = "system";
  let transition;

  function resolvedTheme() {
    if (preference !== "system") return preference;
    return system.matches ? "dark" : "light";
  }

  function paint() {
    const theme = resolvedTheme();
    root.dataset.theme = theme;
    if (toolbar) toolbar.content = theme === "dark" ? "#101614" : "#f4f5f5";
  }

  function apply(value, animate = false) {
    preference = value === "light" || value === "dark" ? value : "system";
    const radio = document.querySelector(`#appearance input[value="${preference}"]`);
    if (radio) radio.checked = true;
    const dropdown = document.querySelector("select#appearance");
    if (dropdown) dropdown.value = preference;

    transition?.skipTransition();
    if (root.dataset.theme === resolvedTheme() || !animate || document.hidden ||
        matchMedia(reducedMotion.media).matches || !document.startViewTransition) {
      paint();
      return;
    }

    // A single viewport crossfade keeps gradients, charts, and fixed menus in sync.
    const next = document.startViewTransition(paint);
    transition = next;
    next.finished.then(() => {
      if (transition === next) transition = undefined;
    });
  }

  function restore(animate = false) {
    let value = preference;
    try { value = localStorage.getItem(key); } catch { /* Storage is optional. */ }
    apply(value, animate);
  }

  restore();
  document.addEventListener("DOMContentLoaded", () => {
    const picker = document.getElementById("appearance");
    if (!picker) return;
    restore();
    picker.addEventListener("change", event => {
      apply(event.target.value, true);
      try {
        if (preference === "system") localStorage.removeItem(key);
        else localStorage.setItem(key, preference);
      } catch { /* The choice still applies to this page. */ }
    });
  });
  system.addEventListener("change", () => {
    if (preference === "system") apply("system", true);
  });
  reducedMotion.addEventListener("change", () => {
    if (reducedMotion.matches) transition?.skipTransition();
  });
  window.addEventListener("storage", event => {
    if (event.key === key || event.key === null) restore(true);
  });
  window.addEventListener("pageshow", event => {
    if (event.persisted) restore();
  });
})();
