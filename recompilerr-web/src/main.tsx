import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import './styles/od-layout.css';
import './styles/tokens.css';
import './styles/components.css';
import './styles/app.css';
import { App } from './App';
import { FormValidationHelper } from './util/FormValidationHelper';

FormValidationHelper.initGlobalListeners();

const rootElement = document.getElementById('root');
if (rootElement) {
  createRoot(rootElement).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}
