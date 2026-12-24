import { createContext } from 'react';
import type { AppContainerType } from './AppContainerType';
import { appContainer } from './appContainer';

export const AppContainerContext = createContext<AppContainerType>(appContainer);
