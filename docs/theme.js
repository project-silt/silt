(() => {
  "use strict";

  const key = "silt.appearance";
  const root = document.documentElement;

  function apply(value) {
    const explicit = value === "light" || value === "dark";
    if (explicit) {
      root.dataset.theme = value;
    } else {
      delete root.dataset.theme;
    }
    const select = document.getElementById("appearance");
    if (select) select.value = explicit ? value : "system";
  }

  function restore() {
    try {
      apply(localStorage.getItem(key));
    } catch {
      apply(root.dataset.theme);
    }
  }

  // Apply the saved choice before the first stylesheet is loaded.
  restore();
  document.addEventListener("DOMContentLoaded", () => {
    const select = document.getElementById("appearance");
    if (!select) return;
    restore();
    select.addEventListener("change", () => {
      const value = select.value;
      apply(value);
      try {
        if (value === "system") localStorage.removeItem(key);
        else localStorage.setItem(key, value);
      } catch {
        // The choice still works for this page when storage is unavailable.
      }
    });
  });
  window.addEventListener("storage", event => {
    if (event.key === key || event.key === null) restore();
  });
  window.addEventListener("pageshow", event => {
    if (event.persisted) restore();
  });
})();
