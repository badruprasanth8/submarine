# realistic test: attach console, reload (content script injects), then run
# the getUserMedia pipeline with full visibility
import asyncio, json, websockets, urllib.request

async def main():
    targets = json.load(urllib.request.urlopen('http://127.0.0.1:9333/json/list'))
    page = next((t for t in targets if t['type'] == 'page' and '8799' in t['url']), None)
    async with websockets.connect(page['webSocketDebuggerUrl'], max_size=10*1024*1024) as ws:
        mid = 0
        async def send(method, params=None):
            nonlocal mid
            mid += 1
            await ws.send(json.dumps({'id': mid, 'method': method, 'params': params or {}}))
            return mid
        async def pump(secs, want_id=None):
            end = asyncio.get_event_loop().time() + secs
            result = None
            while asyncio.get_event_loop().time() < end:
                try:
                    msg = json.loads(await asyncio.wait_for(ws.recv(), timeout=max(0.1, end - asyncio.get_event_loop().time())))
                except asyncio.TimeoutError:
                    break
                m = msg.get('method', '')
                if m == 'Runtime.consoleAPICalled':
                    args = [str(a.get('value', a.get('description','?')))[:150] for a in msg['params']['args']]
                    print('CONSOLE', msg['params']['type'], *args, flush=True)
                elif m == 'Runtime.exceptionThrown':
                    d = msg['params']['exceptionDetails']
                    print('EXCEPTION', str(d.get('exception',{}).get('description', d.get('text','')))[:200], flush=True)
                if want_id and msg.get('id') == want_id:
                    result = msg
            return result
        await send('Runtime.enable')
        await send('Page.enable')
        await send('Page.reload', {'ignoreCache': False})
        await pump(5)
        eval_id = await send('Runtime.evaluate', {'expression': '''
(async () => {
  window.__sl = [];
  window.addEventListener('message', e => { if (e.data && e.data.submarineStatus) window.__sl.push(JSON.stringify(e.data.submarineStatus)); });
  try {
    const s = await navigator.mediaDevices.getUserMedia({audio:true});
    window.__testStream = s;
    await new Promise(r => setTimeout(r, 10000));
    return 'GUM-OK statuses: ' + (window.__sl.join(' ;; ') || 'none');
  } catch (e) { return 'GUM-FAIL ' + e.message + ' statuses: ' + window.__sl.join(';;'); }
})()''', 'awaitPromise': True, 'returnByValue': True})
        resp = await pump(20, eval_id)
        if resp:
            print('RESULT', str(resp.get('result',{}).get('result',{}).get('value'))[:400])
        else:
            print('NO RESULT')
asyncio.run(main())
