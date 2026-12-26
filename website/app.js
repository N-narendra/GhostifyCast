(() => {
  const html = document.documentElement;
  const saved = localStorage.getItem("gc_site_theme");
  const prefersDark = window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches;
  html.dataset.theme = saved || (prefersDark ? "dark" : "light");

  const themeIcon = document.getElementById("themeIcon");
  function syncIcon() {
    if (!themeIcon) return;
    themeIcon.innerHTML = html.dataset.theme === "dark"
      ? `<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M4.93 19.07l1.41-1.41M17.66 6.34l1.41-1.41"/>`
      : `<path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z"/>`;
  }
  syncIcon();

  document.getElementById("themeToggle")?.addEventListener("click", () => {
    html.dataset.theme = html.dataset.theme === "dark" ? "light" : "dark";
    localStorage.setItem("gc_site_theme", html.dataset.theme);
    syncIcon();
  });

  // Lightbox
  const lb = document.getElementById("lightbox");
  const lbImg = document.getElementById("lightboxImg");
  const lbCap = document.getElementById("lightboxCaption");
  document.querySelectorAll("[data-lightbox]").forEach((el) => {
    el.addEventListener("click", () => {
      lbImg.src = el.dataset.lightbox;
      lbCap.textContent = el.dataset.caption || "";
      lb.classList.add("open");
      lb.setAttribute("aria-hidden", "false");
    });
  });
  function closeLb() {
    lb.classList.remove("open");
    lb.setAttribute("aria-hidden", "true");
  }
  document.getElementById("lightboxClose")?.addEventListener("click", closeLb);
  lb?.addEventListener("click", (e) => { if (e.target === lb) closeLb(); });
  document.addEventListener("keydown", (e) => { if (e.key === "Escape") closeLb(); });

  // Live auto-sync latest Windows & Android versions from GitHub manifests
  fetch("https://raw.githubusercontent.com/N-narendra/GhostifyCast/main/updates/windows.json")
    .then((r) => (r.ok ? r.json() : null))
    .then((d) => {
      if (!d || !d.version) return;
      const badge = document.getElementById("winVerBadge");
      if (badge) badge.textContent = `Windows v${d.version}`;
      if (d.downloadUrl) {
        const b1 = document.getElementById("winDownloadBtn");
        const b2 = document.getElementById("navDownloadBtn");
        if (b1) b1.href = d.downloadUrl;
        if (b2) b2.href = d.downloadUrl;
      }
    })
    .catch(() => {});

  fetch("https://raw.githubusercontent.com/N-narendra/GhostifyCast/main/updates/android.json")
    .then((r) => (r.ok ? r.json() : null))
    .then((d) => {
      if (!d || !d.version) return;
      const badge = document.getElementById("apkVerBadge");
      if (badge) badge.textContent = `Android v${d.version}`;
      if (d.downloadUrl) {
        const b = document.getElementById("apkDownloadBtn");
        if (b) b.href = d.downloadUrl;
      }
    })
    .catch(() => {});
})();
