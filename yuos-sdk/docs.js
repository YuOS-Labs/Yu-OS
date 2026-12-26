(function () {
  var STORAGE_KEY = "yuos_sdk_docs_lang";
  var VALID_LANGS = ["python", "node", "go", "rust"];

  function isValid(lang) {
    return VALID_LANGS.indexOf(lang) !== -1;
  }

  // ?lang= wins over the language remembered from another page.
  function preferredLanguage() {
    try {
      var fromUrl = new URLSearchParams(window.location.search).get("lang");
      if (isValid(fromUrl)) return fromUrl;
      var stored = localStorage.getItem(STORAGE_KEY);
      if (isValid(stored)) return stored;
    } catch (_) {}
    return "python";
  }

  function setLanguage(lang) {
    if (!isValid(lang)) lang = "python";
    document.body.setAttribute("data-active-lang", lang);
    try {
      localStorage.setItem(STORAGE_KEY, lang);
    } catch (_) {}
    var options = document.querySelectorAll(".lang-tab");
    for (var i = 0; i < options.length; i++) {
      var isActive = options[i].getAttribute("data-select-lang") === lang;
      options[i].classList.toggle("active", isActive);
      options[i].querySelector("input").checked = isActive;
    }
  }

  // Keep an existing ?lang= in step, so that a reload shows the chosen language.
  function updateUrl(lang) {
    try {
      var url = new URL(window.location.href);
      if (!url.searchParams.has("lang")) return;
      url.searchParams.set("lang", lang);
      history.replaceState(history.state, "", url);
    } catch (_) {}
  }

  document.addEventListener("DOMContentLoaded", function () {
    setLanguage(preferredLanguage());

    var inputs = document.querySelectorAll(".lang-tab input");
    for (var i = 0; i < inputs.length; i++) {
      inputs[i].addEventListener("change", function (e) {
        setLanguage(e.currentTarget.value);
        updateUrl(e.currentTarget.value);
      });
    }
  });

  // Back and Forward can restore a page from before the language changed.
  window.addEventListener("pageshow", function (e) {
    if (e.persisted) setLanguage(preferredLanguage());
  });
})();
