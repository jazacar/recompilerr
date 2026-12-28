import { useCallback, useState } from 'react';
import { useAppContainer } from '../../../di/useAppContainer';
import { AppLogger } from '../../../util/AppLogger';
import { ZipDirectoryReader } from '../../../util/ZipDirectoryReader';
import { useRequestOrder } from '../../app/useRequestOrder';
import type { ConsoleCheck } from './ConsoleCheck';

const TAG = 'useConsoleCheck';
/** After it, the user chooses the console without help. */
const TIMEOUT_MS = 15_000;
const NOTHING: ConsoleCheck = { checking: false, detection: null };

/** Asks the server for the console of a file, from its name and, if it is here, the names in it. */
export function useConsoleCheck() {
  const { gameRepository } = useAppContainer();
  const startRequest = useRequestOrder();
  const [state, setState] = useState<ConsoleCheck>(NOTHING);

  const clear = useCallback(() => {
    startRequest('check');
    setState(NOTHING);
  }, [startRequest]);

  const check = useCallback(
    async (fileName: string, content?: Blob) => {
      const isLatest = startRequest('check');
      setState({ checking: true, detection: null });
      const list = content
        ? await ZipDirectoryReader.readNames(content).catch(() => null)
        : null;
      if (!isLatest()) return;
      let next = NOTHING;
      try {
        const detection = await gameRepository.detectConsole(
          { file_name: fileName, entry_names: list?.names },
          AbortSignal.timeout(TIMEOUT_MS),
        );
        // With names left out, a game can be among them
        const has_game = detection.has_game !== false || list?.complete === false;
        next = { checking: false, detection: { ...detection, has_game } };
      } catch (err) {
        // A server of an earlier version, for example
        AppLogger.warn(TAG, `check - the console was not detected: ${String(err)}`);
      }
      if (isLatest()) setState(next);
    },
    [gameRepository, startRequest],
  );

  return { ...state, check, clear };
}
