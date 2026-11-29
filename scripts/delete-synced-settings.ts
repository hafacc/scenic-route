// Deletes the `settings` collection the app no longer reads, left from when signing in synced settings.
// Run once by hand with `bun run delete-synced-settings`; needs ./service-account.json from the Firebase console.
// Each reader's own settings live in their browser and are untouched; this only removes the server copies.

import { readFileSync } from "node:fs";
import { cert, initializeApp, type ServiceAccount } from "firebase-admin/app";
import { getFirestore } from "firebase-admin/firestore";

const serviceAccount = JSON.parse(
  readFileSync("./service-account.json", "utf-8"),
) as ServiceAccount;

initializeApp({ credential: cert(serviceAccount) });

const settings = getFirestore().collection("settings");
const counted = await settings.count().get();
await getFirestore().recursiveDelete(settings);
console.log(`Deleted ${counted.data().count} settings documents.`);
