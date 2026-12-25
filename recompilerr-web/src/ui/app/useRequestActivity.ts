import { useEffect, useState, useSyncExternalStore } from 'react';
import { useAppContainer } from '../../di/useAppContainer';

const SHOW_DELAY_MS = 150;
// Joins the requests of one action into a single indication
const HIDE_DELAY_MS = 200;

/** True while the server takes more than a moment to answer. */
export function useRequestActivity(): boolean {
  const { requestActivity } = useAppContainer();
  const active = useSyncExternalStore(requestActivity.subscribe, requestActivity.isActive);
  const [visible, setVisible] = useState(false);

  useEffect(() => {
    const timer = window.setTimeout(
      () => setVisible(active),
      active ? SHOW_DELAY_MS : HIDE_DELAY_MS,
    );
    return () => window.clearTimeout(timer);
  }, [active]);

  return visible;
}
