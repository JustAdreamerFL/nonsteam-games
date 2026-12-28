/* Adwaita web kit: shared behaviour for the project pages.
 *
 * window.Adwaita provides:
 *   createI18n({ strings, storageKey })  language switching for [data-i18n]
 *   latestRelease(repo)                 latest GitHub release or null
 */
window.Adwaita = (function () {
  "use strict";

  function storedLanguage(storageKey, supported) {
    try {
      const value = localStorage.getItem(storageKey);
      if (supported.includes(value)) return value;
    } catch (_) {
      /* storage can be unavailable */
    }
    return null;
  }

  function browserLanguage(supported) {
    const languages = navigator.languages && navigator.languages.length
      ? navigator.languages
      : [navigator.language || ""];
    for (const language of languages) {
      const prefix = String(language).toLowerCase().split("-")[0];
      if (supported.includes(prefix)) return prefix;
    }
    return supported[0];
  }

  function createI18n(options) {
    const strings = options.strings;
    const supported = Object.keys(strings);
    const storageKey = options.storageKey || "language";
    let lang = storedLanguage(storageKey, supported) || browserLanguage(supported);

    const i18n = {
      get lang() {
        return lang;
      },
      t(key, ...values) {
        const template = (strings[lang] && strings[lang][key]) || strings[supported[0]][key] || key;
        return template.replace(/\{(\d)\}/g, (_, index) => String(values[Number(index)] ?? ""));
      },
      set(value) {
        if (!supported.includes(value)) return;
        lang = value;
        try {
          localStorage.setItem(storageKey, lang);
        } catch (_) {
          /* storage can be unavailable */
        }
        i18n.apply();
      },
      apply() {
        document.documentElement.lang = lang;
        document.querySelectorAll("[data-i18n]").forEach((element) => {
          element.textContent = i18n.t(element.getAttribute("data-i18n"));
        });
        document.querySelectorAll("[data-i18n-aria]").forEach((element) => {
          element.setAttribute("aria-label", i18n.t(element.getAttribute("data-i18n-aria")));
        });
        document.querySelectorAll(".lang button").forEach((button) => {
          button.setAttribute("aria-pressed", String(button.dataset.lang === lang));
        });
        if (typeof options.onApply === "function") options.onApply(i18n);
      },
    };

    document.querySelectorAll(".lang button").forEach((button) => {
      button.addEventListener("click", () => i18n.set(button.dataset.lang));
    });

    return i18n;
  }

  async function latestRelease(repo, options) {
    const timeout = (options && options.timeout) || 8000;
    if (typeof fetch !== "function") return null;
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), timeout);
    try {
      const response = await fetch(`https://api.github.com/repos/${repo}/releases/latest`, {
        headers: { Accept: "application/vnd.github+json" },
        cache: "no-store",
        referrerPolicy: "no-referrer",
        signal: controller.signal,
      });
      if (!response.ok) return null;
      return await response.json();
    } catch (_) {
      return null;
    } finally {
      clearTimeout(timer);
    }
  }

  return { createI18n, latestRelease };
})();
