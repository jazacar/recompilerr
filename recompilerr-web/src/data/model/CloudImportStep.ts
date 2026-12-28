/** The last step that an import reached. It copies the file in the storage, or downloads it and uploads it again. */
export type CloudImportStep = 'inspecting' | 'copying' | 'downloading' | 'encrypting' | 'uploading';
