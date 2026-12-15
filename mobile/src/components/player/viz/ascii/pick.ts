import { Directory, File, Paths } from 'expo-file-system';
import * as ImagePicker from 'expo-image-picker';
import { logEvent } from '@/lib/diagnostics';
import { useSettings } from '@/settings/store';

/**
 * Lets the user choose the image the Element visualizer draws. The pick is copied into the app's
 * own files (the photo library's link can expire), replacing any earlier pick.
 */
export async function pickElement(): Promise<boolean> {
  const res = await ImagePicker.launchImageLibraryAsync({ mediaTypes: ['images'], quality: 1, allowsEditing: false });
  const asset = res.canceled ? null : res.assets[0];
  if (!asset) return false;
  try {
    const dir = new Directory(Paths.document, 'visualizer');
    if (!dir.exists) dir.create({ intermediates: true, idempotent: true });
    const ext = (asset.fileName?.split('.').pop() ?? asset.uri.split('.').pop() ?? 'jpg').toLowerCase().slice(0, 5);
    const dest = new File(dir, `element-${Date.now()}.${ext}`);
    new File(asset.uri).copy(dest);
    forget(useSettings.getState().vizElement);
    useSettings.getState().setVizElement(dest.uri);
    return true;
  } catch (e) {
    logEvent('error', 'viz', 'Couldn’t keep the chosen image', e);
    return false;
  }
}

/** Back to the stand-in. */
export function resetElement() {
  forget(useSettings.getState().vizElement);
  useSettings.getState().setVizElement(null);
}

function forget(uri: string | null) {
  if (!uri) return;
  try {
    const f = new File(uri);
    if (f.exists) f.delete();
  } catch {
    // Already gone.
  }
}
