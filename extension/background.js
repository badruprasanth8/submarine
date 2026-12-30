// Submarine service worker: currently only a status relay endpoint. The
// extension deliberately keeps no persistent state here — enrollment lives
// in chrome.storage.local and inference in per-tab page workers — so the
// service worker can be killed and restarted freely by the browser.
self.addEventListener('message', () => {});
