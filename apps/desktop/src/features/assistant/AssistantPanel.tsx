import { createElement } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { AgentSession, AgentSessionPage, McpClientTool, ModelProvider, ServiceTool } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { localizedError } from '@/shared/i18n'
import { AssistantView, CreateConversation, type TranslateAssistant } from './AssistantView'
import { ConversationView } from './ConversationView'

const AssistantPanel = component<{ revision: number } & { onSettings?: (...args: []) => unknown }>((scope, props) => {
  const { t, locale } = desktopStrings()
  const models = observableState<ModelProvider[]>([]),
    tools = observableState<ServiceTool[]>([]),
    listing = observableState<AgentSessionPage>({ items: [], page: 1, total: 0, pages: 1 }),
    session = observableState<AgentSession | null>(null)
  const externalTools = observableState<McpClientTool[]>([])
  const sessionProviderId = observableState('')
  const providerId = observableState(''),
    title = observableState(''),
    selectedTools = observableState<string[]>([]),
    prompt = observableState(''),
    rename = observableState(''),
    error = observableState<unknown>(null),
    busy = observableState(''),
    creating = observableState(false),
    selectedId = observableState('')
  const recording = observableState(false)
  let cancelRecording: (() => void) | undefined
  let finishRecording: (() => void) | undefined
  let replyAudio: HTMLAudioElement | undefined
  let replyAudioUrl: string | undefined
  const speaking = observableState('')
  const canRecord = typeof MediaRecorder !== 'undefined' && !!navigator.mediaDevices?.getUserMedia
  const maxAudioBytes = 10 * 1024 * 1024
  let serial = 0,
    timer: ReturnType<typeof setInterval> | undefined
  const active = derived(() => session.value?.state === 'running' || session.value?.state === 'awaiting_approval')
  const supportsTranscription = derived(() =>
    models.value.some(
      ({ config }) =>
        config.id === session.value?.provider_id &&
        config.enabled &&
        (config.protocol === 'openai_chat' || config.protocol === 'openai_responses'),
    ),
  )
  const pending = derived(() => session.value?.messages.flatMap((m) => m.tools).find((c) => c.state === 'pending'))
  const available = derived(() => models.value.filter((p) => p.config.enabled))
  const toolQuery = observableState('')
  const visibleTools = derived(() => {
    const query = toolQuery.value.trim().toLocaleLowerCase()
    return tools.value.filter(
      (tool) => !query || `${tool.name} ${tool.description} ${toolName(tool.name)}`.toLocaleLowerCase().includes(query),
    )
  })
  const toolName = (name: string) => {
    const remote = externalTools.value.find((tool) => tool.name === name)
    return remote
      ? `${remote.server_name} / ${remote.original_name}`
      : name.startsWith('moviepilot_') && tools.value.some((tool) => tool.name === name)
        ? t(`serviceTool_${name}`)
        : name
  }
  async function task(name: string, action: () => Promise<void>) {
    if (busy.value) return
    busy.value = name
    error.value = null
    try {
      await action()
    } catch (e) {
      error.value = e
    } finally {
      busy.value = ''
    }
  }
  async function transcribeAudio(audio: Blob, current: AgentSession) {
    if (!audio.size || audio.size > maxAudioBytes) throw { code: 'agent_audio_input' }
    const encoded = await new Promise<string>((resolve, reject) => {
      const reader = new FileReader()
      reader.onload = () => resolve(String(reader.result).split(',')[1] ?? '')
      reader.onerror = () => reject(reader.error)
      reader.readAsDataURL(audio)
    })
    const transcript = await api({
      type: 'transcribe_agent_audio',
      args: { provider_id: current.provider_id, audio: encoded, model: null, language: null },
    })
    if (session.value?.id === current.id) {
      prompt.value = [prompt.value.trim(), transcript].filter(Boolean).join('\n')
    }
  }
  async function transcribe(file: File) {
    const current = session.value
    if (!current || active.value) return
    await task('transcribe', () => transcribeAudio(file, current))
  }
  function stopSpeaking() {
    replyAudio?.pause()
    if (replyAudioUrl) URL.revokeObjectURL(replyAudioUrl)
    replyAudio = undefined
    replyAudioUrl = undefined
    speaking.value = ''
  }
  async function speak(messageId: string) {
    if (speaking.value === messageId) {
      stopSpeaking()
      return
    }
    const current = session.value
    if (!current) return
    await task('speak', async () => {
      stopSpeaking()
      const encoded = await api({
        type: 'speak_agent_message',
        args: { session_id: current.id, message_id: messageId, model: null, voice: null },
      })
      if (session.value?.id !== current.id) return
      const bytes = Uint8Array.from(atob(encoded), (character) => character.charCodeAt(0))
      replyAudioUrl = URL.createObjectURL(new Blob([bytes], { type: 'audio/mpeg' }))
      const audio = new Audio(replyAudioUrl)
      replyAudio = audio
      speaking.value = messageId
      audio.onended = () => {
        if (replyAudio === audio) stopSpeaking()
      }
      audio.onerror = () => {
        if (replyAudio !== audio) return
        stopSpeaking()
        error.value = { code: 'agent_audio_playback' }
      }
      try {
        await audio.play()
      } catch (cause) {
        if (replyAudio === audio) stopSpeaking()
        throw cause
      }
    })
  }
  async function toggleRecording() {
    if (finishRecording) {
      finishRecording()
      return
    }
    const current = session.value
    if (!canRecord || !current || active.value) return
    await task('record', async () => {
      let cancelled = false
      cancelRecording = () => {
        cancelled = true
      }
      let stream: MediaStream | undefined
      try {
        stream = await navigator.mediaDevices.getUserMedia({ audio: true })
        if (cancelled) return
        const mimeType = ['audio/webm;codecs=opus', 'audio/webm', 'audio/mp4', 'audio/ogg;codecs=opus'].find((type) =>
          MediaRecorder.isTypeSupported(type),
        )
        const recorder = new MediaRecorder(stream, mimeType ? { mimeType } : undefined)
        const audio = await new Promise<Blob | null>((resolve, reject) => {
          const chunks: Blob[] = []
          let bytes = 0
          finishRecording = () => {
            if (recorder.state === 'recording') recorder.stop()
            recording.value = false
          }
          cancelRecording = () => {
            cancelled = true
            finishRecording?.()
            resolve(null)
          }
          recorder.ondataavailable = ({ data }) => {
            if (cancelled) return
            bytes += data.size
            if (bytes > maxAudioBytes) {
              reject({ code: 'agent_audio_input' })
              finishRecording?.()
            } else if (data.size) {
              chunks.push(data)
            }
          }
          recorder.onstop = () => resolve(new Blob(chunks, { type: recorder.mimeType }))
          recorder.onerror = () => reject(new Error(t('assistantRecordFailed')))
          recorder.start(1000)
          recording.value = true
        })
        for (const track of stream.getTracks()) track.stop()
        stream = undefined
        if (audio && !cancelled) {
          busy.value = 'transcribe'
          await transcribeAudio(audio, current)
        }
      } finally {
        for (const track of stream?.getTracks() ?? []) track.stop()
        cancelRecording = undefined
        finishRecording = undefined
        recording.value = false
      }
    })
  }
  async function load() {
    await task('load', async () => {
      ++serial
      const [providers, catalog, list, external] = await Promise.all([
        api({ type: 'model_providers' }),
        api({ type: 'service_tools' }),
        api({ type: 'agent_sessions', args: { page: listing.value.page } }),
        api({ type: 'mcp_client_tools' }),
      ])
      models.value = providers
      externalTools.value = external
      tools.value = [
        ...catalog,
        ...external.map((tool) => ({
          name: tool.name,
          description: tool.description,
          input_schema: tool.input_schema,
          read_only: false,
        })),
      ]
      listing.value = list
      if (!providerId.value) providerId.value = providers.find((p) => p.config.enabled)?.config.id ?? ''
      if (!selectedTools.value.length)
        selectedTools.value = catalog.filter((t) => t.read_only && t.name.startsWith('moviepilot_')).map((t) => t.name)
    })
  }
  async function refresh() {
    if (!desktop || busy.value) return
    const epoch = ++serial,
      id = selectedId.value
    try {
      const [list, detail] = await Promise.all([
        api({ type: 'agent_sessions', args: { page: listing.value.page } }),
        id ? api({ type: 'agent_session', args: { id } }) : Promise.resolve(null),
      ])
      if (epoch !== serial || id !== selectedId.value) return
      listing.value = list
      session.value = detail
    } catch (e) {
      if (epoch === serial) error.value = e
    }
  }
  async function reload() {
    await load()
    await refresh()
  }
  async function select(id: string) {
    await task('select', async () => {
      ++serial
      const detail = await api({ type: 'agent_session', args: { id } })
      selectedId.value = id
      session.value = detail
      rename.value = detail.title
      sessionProviderId.value = detail.provider_id
      prompt.value = ''
      creating.value = false
    })
  }
  async function create() {
    await task('create', async () => {
      ++serial
      const result = await api({
        type: 'create_agent_session',
        args: {
          provider_id: providerId.value,
          title: title.value.trim() || t('assistantDefaultTitle'),
          tools: [...selectedTools.value],
        },
      })
      selectedId.value = result.id
      session.value = result
      rename.value = result.title
      sessionProviderId.value = result.provider_id
      prompt.value = ''
      creating.value = false
      title.value = ''
      listing.value = await api({ type: 'agent_sessions', args: { page: 1 } })
    })
  }
  async function send() {
    if (!session.value || !prompt.value.trim()) return
    const text = prompt.value
    await task('send', async () => {
      ++serial
      const current = session.value
      if (!current) return
      session.value = await api({
        type: 'send_agent_message',
        args: { id: current.id, revision: current.revision, prompt: text },
      })
      if (prompt.value === text) prompt.value = ''
    })
  }
  async function review(allow: boolean) {
    const call = pending.value
    if (!session.value || !call) return
    await task('review', async () => {
      ++serial
      const current = session.value
      if (!current) return
      session.value = await api({
        type: 'review_agent_tool',
        args: { id: current.id, revision: current.revision, call_id: call.id, allow },
      })
    })
  }
  async function stop() {
    if (!session.value) return
    await task('stop', async () => {
      ++serial
      const selected = session.value
      if (!selected) return
      const current = await api({ type: 'agent_session', args: { id: selected.id } })
      session.value = await api({ type: 'stop_agent_session', args: { id: current.id, revision: current.revision } })
    })
  }
  async function switchProvider() {
    if (!session.value) return
    await task('provider', async () => {
      ++serial
      const current = session.value
      if (!current) return
      session.value = await api({
        type: 'set_agent_provider',
        args: { id: current.id, revision: current.revision, provider_id: sessionProviderId.value },
      })
    })
  }
  async function reloadConversation() {
    error.value = null
    await refresh()
  }
  async function saveTitle() {
    if (!session.value) return
    await task('rename', async () => {
      ++serial
      const current = session.value
      if (!current) return
      session.value = await api({
        type: 'rename_agent_session',
        args: { id: current.id, revision: current.revision, title: rename.value },
      })
      listing.value = await api({ type: 'agent_sessions', args: { page: listing.value.page } })
    })
  }
  async function remove() {
    if (!session.value || !confirm(t('assistantDeleteChatConfirm'))) return
    await task('delete', async () => {
      ++serial
      const current = session.value
      if (!current) return
      await api({ type: 'delete_agent_session', args: { id: current.id, revision: current.revision } })
      selectedId.value = ''
      session.value = null
      listing.value = await api({ type: 'agent_sessions', args: { page: listing.value.page } })
    })
  }
  async function changePage(page: number) {
    listing.value.page = page
    await refresh()
  }
  scope.watch(
    () => props.revision,
    () => void refresh(),
  )
  scope.watch(() => session.value?.id, stopSpeaking)
  scope.mount(() => {
    if (desktop) {
      void load()
      timer = setInterval(() => {
        if (session.value?.state === 'running') void refresh()
      }, 750)
    }
  })
  scope.dispose(() => {
    ++serial
    clearInterval(timer)
    cancelRecording?.()
    session.value = null
    stopSpeaking()
  })
  const renderContent = () => {
    const language = locale.value
    const busyAction = busy.value
    const current = session.value
    const translate: TranslateAssistant = (key, params = {}) => t(key, params, { locale: language })
    return createElement(AssistantView, {
      available: desktop,
      busy: !!busyAction,
      error: error.value ? errorMessage(error.value) : '',
      listing: { ...listing.value },
      selected: selectedId.value,
      createForm:
        creating.value &&
        createElement(CreateConversation, {
          busy: !!busyAction,
          providers: available.value,
          provider: providerId.value,
          title: title.value,
          query: toolQuery.value,
          total: tools.value.length,
          selectedCount: selectedTools.value.length,
          tools: visibleTools.value.map((tool) => ({
            id: tool.name,
            label: toolName(tool.name),
            readOnly: tool.read_only,
            selected: selectedTools.value.includes(tool.name),
          })),
          setProvider: (value) => {
            providerId.value = value
          },
          setTitle: (value) => {
            title.value = value
          },
          setQuery: (value) => {
            toolQuery.value = value
          },
          changeTool: (id, checked) => {
            selectedTools.value = checked
              ? [...selectedTools.value, id]
              : selectedTools.value.filter((item) => item !== id)
          },
          submit: create,
          t: translate,
        }),
      conversation: current
        ? createElement(ConversationView, {
            key: current.id,
            session: current,
            providers: available.value,
            busy: !!busyAction,
            active: active.value,
            pendingId: pending.value?.id,
            chat: {
              title: rename.value,
              provider: sessionProviderId.value,
              setTitle: (value) => {
                rename.value = value
              },
              setProvider: (value) => {
                sessionProviderId.value = value
              },
              save: saveTitle,
              remove,
              switchProvider,
            },
            prompt: prompt.value,
            audio: {
              supported: supportsTranscription.value,
              canRecord,
              recording: recording.value,
              transcribing: busyAction === 'transcribe',
              speaking: speaking.value,
              speak,
              record: toggleRecording,
              transcribe,
            },
            toolName,
            reason: (code) => localizedError(code, t('assistantFailed')),
            review,
            setPrompt: (value) => {
              prompt.value = value
            },
            send,
            stop,
            reload: reloadConversation,
            t: translate,
          })
        : null,
      toggleCreate: () => {
        creating.value = !creating.value
      },
      reload,
      settings: () => props.onSettings?.(),
      open: select,
      changePage,
      t: translate,
    })
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default AssistantPanel
