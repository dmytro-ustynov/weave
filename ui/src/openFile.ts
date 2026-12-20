import { createContext } from 'react';
import type { FileRoot } from './types';

/** Opens a file from one of the browsable folders in an editor tab. */
export const OpenFileContext = createContext<(root: FileRoot, path: string) => void>(() => undefined);
