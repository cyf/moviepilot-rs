export function animatePage(heading: HTMLElement | null, content: HTMLElement | null, direction: number) {
  const motion = window.matchMedia('(prefers-reduced-motion: reduce)')
  const animations =
    !motion.matches && heading?.animate && content?.animate
      ? [
          heading.animate(
            [
              { opacity: 0.55, transform: `translate(${direction * 12}px, 5px)` },
              { opacity: 1, transform: 'none' },
            ],
            { duration: 190, easing: 'ease-out' },
          ),
          content.animate([{ opacity: 0.74 }, { opacity: 1 }], { duration: 200, easing: 'ease-out' }),
        ]
      : []
  function cancel() {
    for (const animation of animations) animation.cancel()
  }
  if (animations.length) {
    motion.addEventListener('change', cancel, { once: true })
    void Promise.allSettled(animations.map((animation) => animation.finished)).then(() =>
      motion.removeEventListener('change', cancel),
    )
  }
  return () => {
    motion.removeEventListener('change', cancel)
    cancel()
  }
}
