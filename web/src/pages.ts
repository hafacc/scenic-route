export interface AppPage {
  file: string; // what `vite build` writes into out/
  path: string; // where a link to it lands, relative to the deploy root
  // Relative to the page; every page sits at the site root.
  href: string;
  label: string; // the menu row's words
}

export const LENSES_PAGE: AppPage = {
  file: "index.html",
  path: "",
  href: "./",
  label: "Lenses",
};

// A file, not a directory index: artifact paths resolve against the document.
export const EXPLORER_PAGE: AppPage = {
  file: "explorer.html",
  path: "explorer",
  href: "explorer",
  label: "Explorer",
};

export const ABOUT_PAGE: AppPage = {
  file: "about.html",
  path: "about",
  href: "about",
  label: "About",
};

export const PRIVACY_PAGE: AppPage = {
  file: "privacy.html",
  path: "privacy",
  href: "privacy",
  label: "Privacy policy",
};

export const SUPPORT_PAGE: AppPage = {
  file: "support.html",
  path: "support",
  href: "support",
  label: "Support",
};

export const APP_PAGES: readonly AppPage[] = [
  LENSES_PAGE,
  EXPLORER_PAGE,
  ABOUT_PAGE,
  PRIVACY_PAGE,
  SUPPORT_PAGE,
];

export const SHELL_EXTRAS: readonly string[] = [
  "404.html",
  "manifest.webmanifest",
];
