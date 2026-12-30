// Submarine content script: injects the page-context hook that wraps
// getUserMedia, relays control messages, and keeps the page hook supplied
// with the enrollment stored by the popup. Runs at document_start so the
// wrapper is in place before any meeting application asks for the mic.
(function () {
  console.log('[submarine] content script alive', location.href);
  const extBase = chrome.runtime.getURL('');
  // document_start fires before documentElement exists on some navigations
  // — retry until the document is ready to accept the injected hook or the
  // wrapper silently never installs (observed empirically on fresh loads).
  function inject() {
    const target = document.head || document.documentElement;
    if (!target) return setTimeout(inject, 10);
    const script = document.createElement('script');
    script.src = chrome.runtime.getURL('page-hook.js');
    script.dataset.submarineBase = extBase;
    target.appendChild(script);
    script.onload = () => script.remove();
  }
  inject();

  function pushEnrollment() {
    chrome.storage.local.get(['submarineEnrollment', 'submarineEnabled', 'submarineDisabledHosts'], (data) => {
      if (data.submarineEnrollment) {
        // stored as a plain array of floats — structured-clone friendly
        window.postMessage({
          submarineControl: 'enrollment',
          detail: { samples: data.submarineEnrollment },
        }, '*');
      }
      // per-site off-switch: the hook stays injected (zero timing risk) but
      // passes audio through unprocessed — no inference cost, no behavior
      // change beyond identity. Runs per-frame, so an embedded meeting iframe
      // obeys ITS host's setting rather than the outer page's.
      const hostDisabled = (data.submarineDisabledHosts || []).includes(location.hostname);
      const enabled = data.submarineEnabled !== false && !hostDisabled;
      window.postMessage({
        submarineControl: enabled ? 'enable' : 'disable',
        detail: {},
      }, '*');
    });
  }

  // initial push once the hook has had a tick to install, plus live updates
  setTimeout(pushEnrollment, 100);
  chrome.storage.onChanged.addListener((changes, area) => {
    if (area === 'local' && (changes.submarineEnrollment || changes.submarineEnabled || changes.submarineDisabledHosts)) pushEnrollment();
  });

  chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
    if (!msg || !msg.submarineControl) return;
    if (msg.submarineControl === 'refresh') pushEnrollment();
    else window.postMessage({ submarineControl: msg.submarineControl, detail: msg.detail }, '*');
    sendResponse({ ok: true });
    return true;
  });

  window.addEventListener('message', (event) => {
    if (event.source !== window || !event.data || !event.data.submarineStatus) return;
    chrome.runtime.sendMessage({ submarineStatus: event.data.submarineStatus }).catch(() => {});
  });
})();
