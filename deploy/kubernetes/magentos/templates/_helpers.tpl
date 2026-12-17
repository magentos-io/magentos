{{- define "magentos.name" -}}
{{- default .Release.Name .Values.nameOverride | trunc 40 | trimSuffix "-" -}}
{{- end -}}

{{- define "magentos.labels" -}}
app.kubernetes.io/name: magentos
app.kubernetes.io/instance: {{ .Release.Name }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
helm.sh/chart: {{ .Chart.Name }}-{{ .Chart.Version }}
{{- end -}}

{{- define "magentos.selector" -}}
app.kubernetes.io/name: magentos
app.kubernetes.io/instance: {{ .root.Release.Name }}
app.kubernetes.io/component: {{ .component }}
{{- end -}}

{{- define "magentos.image" -}}
{{ .root.Values.image.prefix }}/{{ .component }}:{{ default .root.Chart.AppVersion .root.Values.image.tag }}
{{- end -}}

{{- /* The Secret that holds the root keys and the operator token. */ -}}
{{- define "magentos.secretName" -}}
{{- if .Values.secrets.existingSecret -}}{{ .Values.secrets.existingSecret }}{{- else -}}{{ include "magentos.name" . }}-keys{{- end -}}
{{- end -}}

{{- define "magentos.postgresHost" -}}
{{- if .Values.postgres.bundled.enabled -}}{{ include "magentos.name" . }}-postgres{{- else -}}{{ required "postgres.host is required (or enable postgres.bundled)" .Values.postgres.host }}{{- end -}}
{{- end -}}

{{- define "magentos.postgresSecret" -}}
{{- if .Values.postgres.bundled.enabled -}}{{ include "magentos.name" . }}-postgres{{- else -}}{{ required "postgres.existingSecret is required (a Secret with the key `password`)" .Values.postgres.existingSecret }}{{- end -}}
{{- end -}}

{{- define "magentos.natsUrl" -}}
{{- if .Values.nats.url -}}{{ .Values.nats.url }}{{- else -}}nats://{{ include "magentos.name" . }}-nats:4222{{- end -}}
{{- end -}}

{{- /* The password is read from a Secret into POSTGRES_PASSWORD, which the URL expands. */ -}}
{{- define "magentos.databaseEnv" -}}
- name: POSTGRES_PASSWORD
  valueFrom:
    secretKeyRef:
      name: {{ include "magentos.postgresSecret" .root }}
      key: password
- name: DATABASE_URL
  value: "postgres://{{ .root.Values.postgres.user }}:$(POSTGRES_PASSWORD)@{{ include "magentos.postgresHost" .root }}:{{ .root.Values.postgres.port }}/{{ .database }}{{ if .root.Values.postgres.bundled.enabled }}?sslmode=disable{{ else }}?sslmode={{ .root.Values.postgres.sslmode }}{{ end }}"
{{- end -}}

{{- define "magentos.secretEnv" -}}
{{- range $name, $ref := . }}
- name: {{ $name }}
  valueFrom:
    secretKeyRef:
      name: {{ $ref.secretName }}
      key: {{ $ref.key }}
{{- end }}
{{- end -}}

{{- define "magentos.userEnv" -}}
{{- range $name, $value := . }}
- name: {{ $name }}
  value: {{ $value | quote }}
{{- end }}
{{- end -}}
