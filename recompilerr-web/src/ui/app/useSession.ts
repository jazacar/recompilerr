import { useContext } from 'react';
import type { SessionContextValue } from './SessionContextValue';
import { sessionReactContext } from './sessionReactContext';

export function useSession(): SessionContextValue {
  return useContext(sessionReactContext);
}
