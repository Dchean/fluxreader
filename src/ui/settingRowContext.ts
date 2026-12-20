import { createContext, useContext } from 'react';

export const SettingRowLabelContext = createContext<string | null>(null);

export function useSettingRowLabel(): string | null {
  return useContext(SettingRowLabelContext);
}
