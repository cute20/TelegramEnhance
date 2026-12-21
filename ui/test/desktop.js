// Injected by Playwright only. __deskInvoke is a Python binding, not a network request.
(() => {
  const mock = window.mockDesktop = { opened: [], paths: [], selected: null, completed: [] }
  window.__TAURI_INTERNALS__ = {
    transformCallback: (fn) => fn,
    async invoke(cmd, args) {
      switch (cmd) {
        case 'plugin:event|listen':
          if (args.event !== 'desk-request-quit') throw Error(args.event)
          mock.requestQuit = args.handler
          return 1
        case 'plugin:event|unlisten':
          return
        case 'pick_directory':
          mock.paths.push(args.current)
          return mock.selected
        case 'open_telegram':
          mock.opened.push(args.url)
          return
        case 'desk_api': {
          const input = JSON.parse(JSON.stringify(args.input))
          if (mock.holdNext?.(input)) {
            mock.holdNext = null
            await new Promise(resolve => { mock.release = resolve })
            mock.release = null
          }
          const reply = await window.__deskInvoke(input)
          mock.completed.push(input)
          if (reply.lost) throw new Error('Lost acknowledgement')
          if (reply.error) throw reply.error
          return reply.ok
        }
        default:
          throw Error(cmd)
      }
    },
  }
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} }
})()
