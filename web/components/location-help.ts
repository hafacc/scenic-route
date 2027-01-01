import { SITE_NAME, SITE_URL } from "../src/site";
import { isIos } from "./in-app-browser";

const HOST = new URL(SITE_URL).host;

// The browser needs android's own permission too, and its refusal looks the same to the page.
const ANDROID_CHROME =
  "If it is already allowed, turn on Location in Android Settings › Apps › Chrome › Permissions.";

const ANY_BROWSER =
  "Location access is blocked — enable it in your browser settings.";

/** Says how to unblock location in the browser or installed app showing the page. */
export function blockedLocationHint(
  agent: string,
  touchPoints: number,
  standalone: boolean,
): string {
  if (isIos(agent, touchPoints)) {
    if (standalone) {
      // iOS copies cookies from Safari only at install, so the installed app has its own permissions.
      return `Location is blocked for this app — allow it in iOS Settings › Privacy & Security › Location Services › ${SITE_NAME}, then tap the location button. If ${SITE_NAME} is not listed, remove it from the Home Screen and add it again.`;
    } else if (/CriOS|FxiOS|EdgiOS|OPiOS|OPT\/|DuckDuckGo/.test(agent)) {
      return ANY_BROWSER;
    } else {
      return "Location is blocked — allow it in iOS Settings › Privacy & Security › Location Services › Safari Websites, then reload this page.";
    }
  } else if (/Android/.test(agent)) {
    const isChrome =
      /Chrome\//.test(agent) && !/SamsungBrowser|EdgA|OPR\//.test(agent);
    // An installed app on android uses the site permission of the browser that installed it.
    if (standalone) {
      return isChrome
        ? `Location is blocked for this app — in Chrome, open ⋮ › Settings › Site settings › Location and allow ${HOST}, then tap the location button. ${ANDROID_CHROME}`
        : `Location is blocked for this app — allow it for ${HOST} in the settings of the browser you installed it from, then tap the location button.`;
    } else {
      return isChrome
        ? `Location is blocked — open ⋮ › Site controls › Permissions and allow Location, then tap the location button. ${ANDROID_CHROME}`
        : ANY_BROWSER;
    }
  } else {
    return ANY_BROWSER;
  }
}
