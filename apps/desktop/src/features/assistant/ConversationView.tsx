import { Button, Field, Input, MessageBar, MessageBarBody, Textarea } from '@fluentui/react-components'
import { ArrowClockwiseRegular, AttachRegular, SendRegular, Speaker2Regular } from '@fluentui/react-icons'
import { useLayoutEffect, useRef } from 'react'
import type { AgentSession, ModelProvider } from '@/shared/api/generated'
import { ProviderField, type TranslateAssistant } from './AssistantView'

type ChatActions = {
  title: string
  provider: string
  setTitle: (title: string) => void
  setProvider: (provider: string) => void
  save: () => void
  remove: () => void
  switchProvider: () => void
}

export function ConversationView({
  session,
  providers,
  busy,
  active,
  pendingId,
  chat,
  prompt,
  audio,
  toolName,
  reason,
  review,
  setPrompt,
  send,
  stop,
  reload,
  t,
}: {
  session: AgentSession
  providers: ModelProvider[]
  busy: boolean
  active: boolean
  pendingId?: string
  chat: ChatActions
  prompt: string
  audio: {
    supported: boolean
    canRecord: boolean
    recording: boolean
    transcribing: boolean
    speaking: string
    speak: (id: string) => void
    record: () => void
    transcribe: (file: File) => void
  }
  toolName: (name: string) => string
  reason: (code: string) => string
  review: (allow: boolean) => void
  setPrompt: (value: string) => void
  send: () => void
  stop: () => void
  reload: () => void
  t: TranslateAssistant
}) {
  const list = useRef<HTMLOListElement>(null)
  const audioFile = useRef<HTMLInputElement>(null)
  const follow = useRef(true)
  const revision = session.revision
  useLayoutEffect(() => {
    if (revision && follow.current && list.current) list.current.scrollTop = list.current.scrollHeight
  }, [revision])
  return (
    <section className="assistant-conversation" aria-label={t('assistantConversation')}>
      <div className="assistant-chat-heading">
        <h2>{session.title}</h2>
        <span role="status" className="assistant-muted">
          {t(`assistantState_${session.state}`)}
        </span>
      </div>
      <details className="assistant-chat-settings">
        <summary>{t('assistantChatSettings')}</summary>
        <div className="assistant-chat-actions">
          <form
            onSubmit={(event) => {
              event.preventDefault()
              chat.save()
            }}
          >
            <Field label={t('assistantChatTitle')}>
              <Input maxLength={120} value={chat.title} required onChange={(_, data) => chat.setTitle(data.value)} />
            </Field>
            <div className="assistant-toolbar">
              <Button size="small" type="submit" disabled={busy}>
                {t('save')}
              </Button>
              <Button size="small" appearance="subtle" disabled={busy || active} onClick={chat.remove}>
                {t('assistantDeleteChat')}
              </Button>
            </div>
          </form>
          <div>
            <ProviderField
              providers={providers}
              value={chat.provider}
              setValue={chat.setProvider}
              disabled={busy || active}
              t={t}
            />
            <Button
              size="small"
              disabled={busy || active || !chat.provider || chat.provider === session.provider_id}
              onClick={chat.switchProvider}
            >
              {t('assistantApplyProvider')}
            </Button>
          </div>
        </div>
      </details>
      {session.error_code && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{reason(session.error_code)}</MessageBarBody>
        </MessageBar>
      )}
      <ol
        ref={list}
        className="assistant-messages"
        aria-label={t('assistantMessages')}
        onScroll={(event) => {
          const { scrollHeight, scrollTop, clientHeight } = event.currentTarget
          follow.current = scrollHeight - scrollTop - clientHeight < 80
        }}
      >
        {session.messages.map((message) => (
          <li key={message.id} className={`assistant-message ${message.role === 'user' ? 'user' : ''}`}>
            <strong>{message.role === 'user' ? t('assistantYou') : t('assistant')}</strong>
            {message.text && <p className="assistant-content">{message.text}</p>}
            {audio.supported && message.role === 'assistant' && message.text.trim() && !message.incomplete && (
              <Button
                className="assistant-read-aloud"
                size="small"
                appearance="subtle"
                icon={<Speaker2Regular />}
                disabled={busy}
                onClick={() => audio.speak(message.id)}
              >
                {t(audio.speaking === message.id ? 'assistantStopSpeaking' : 'assistantSpeak')}
              </Button>
            )}
            {message.incomplete && (
              <p className="assistant-muted">
                {t(
                  session.state === 'running' && message.id === session.messages.at(-1)?.id
                    ? 'assistantStreaming'
                    : 'assistantIncomplete',
                )}
              </p>
            )}
            {message.tools.map((call) => {
              const approval = session.state === 'awaiting_approval' && pendingId === call.id
              return (
                <details key={call.id} open={approval} className="assistant-tool-call">
                  <summary>
                    {call.source_label || toolName(call.name)} · {t(`assistantToolState_${call.state}`)}
                  </summary>
                  <p className="assistant-muted">{t('assistantArguments')}</p>
                  <pre>{JSON.stringify(call.arguments, null, 2)}</pre>
                  {call.error_code && <p className="assistant-muted">{reason(call.error_code)}</p>}
                  {Boolean(call.result) && (
                    <>
                      <p className="assistant-muted">{t('assistantResult')}</p>
                      <pre>{JSON.stringify(call.result, null, 2)}</pre>
                    </>
                  )}
                  {approval && (
                    <>
                      <p className="assistant-muted">{t('assistantApprovalHint')}</p>
                      <div className="assistant-toolbar">
                        <Button appearance="primary" disabled={busy} onClick={() => review(true)}>
                          {t('assistantApprove')}
                        </Button>
                        <Button disabled={busy} onClick={() => review(false)}>
                          {t('assistantDeny')}
                        </Button>
                      </div>
                    </>
                  )}
                </details>
              )
            })}
          </li>
        ))}
      </ol>
      {session.state === 'running' && (
        <p role="status" className="assistant-muted">
          {t('assistantWorking')}
        </p>
      )}
      <form
        className="assistant-composer"
        onSubmit={(event) => {
          event.preventDefault()
          send()
        }}
      >
        <Field label={t('assistantPrompt')}>
          <Textarea
            value={prompt}
            rows={3}
            maxLength={16384}
            required
            disabled={busy || active}
            resize="vertical"
            onChange={(_, data) => setPrompt(data.value)}
          />
        </Field>
        <div className="assistant-composer-actions">
          <div className="assistant-toolbar">
            <Button
              appearance="primary"
              type="submit"
              icon={<SendRegular />}
              disabled={busy || active || !prompt.trim()}
            >
              {t('assistantSend')}
            </Button>
            {active && (
              <Button disabled={busy} onClick={stop}>
                {t('assistantStop')}
              </Button>
            )}
            <Button appearance="subtle" icon={<ArrowClockwiseRegular />} disabled={busy} onClick={reload}>
              {t('assistantReloadConversation')}
            </Button>
            {audio.supported && audio.canRecord && (
              <Button appearance="subtle" disabled={active || (busy && !audio.recording)} onClick={audio.record}>
                {t(audio.recording ? 'assistantStopRecording' : 'assistantRecordAudio')}
              </Button>
            )}
            {audio.supported && (
              <>
                <Button
                  appearance="subtle"
                  icon={<AttachRegular />}
                  disabled={busy || active}
                  onClick={() => audioFile.current?.click()}
                >
                  {t(audio.transcribing ? 'assistantTranscribing' : 'assistantTranscribeAudio')}
                </Button>
                <input
                  ref={audioFile}
                  hidden
                  type="file"
                  accept=".wav,.ogg,.flac,.webm,.m4a,.mp3"
                  disabled={busy || active}
                  onChange={(event) => {
                    const file = event.currentTarget.files?.[0]
                    event.currentTarget.value = ''
                    if (file) audio.transcribe(file)
                  }}
                />
              </>
            )}
          </div>
        </div>
      </form>
    </section>
  )
}
